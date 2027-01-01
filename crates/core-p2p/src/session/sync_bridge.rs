use std::sync::Arc;
use std::sync::atomic::Ordering;

use core_db::Database;
use core_net::NetClient;
use core_types::{AppError, AppResult, InstanceLockManager, TaskNode};

use super::P2pRoomManager;
use super::types::{
    GuestSyncEndpoint, P2pRoomPhase, P2pRoomRole, P2pRoomStateDto, Socks5ChunkFetcher,
};
use crate::runtime::cleanup_stale_orphaned_daemons;
use crate::scaffolding::ScaffoldingClient;
use crate::sync::{
    ExecuteP2pSyncReq, P2pSyncPreviewDto, P2pSyncResultDto, RoomSyncManifest,
    execute_p2p_environment_sync, preview_p2p_environment_sync, validate_room_manifest,
};
use crate::tunnel::socks5_connect;

impl P2pRoomManager {
    pub async fn preview_environment_sync(
        &self,
        db: &Database,
        net: &NetClient,
        cf_api_key: Option<String>,
        target_instance_id: Option<&str>,
    ) -> AppResult<P2pSyncPreviewDto> {
        let manifest = self.get_or_fetch_guest_manifest().await?;
        preview_p2p_environment_sync(
            db,
            &self.paths,
            net,
            cf_api_key,
            &manifest,
            target_instance_id,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn execute_environment_sync(
        &self,
        db: &Database,
        net: &NetClient,
        locks: &InstanceLockManager,
        cf_api_key: Option<String>,
        req: &ExecuteP2pSyncReq,
        is_instance_running: impl Fn(&str) -> bool,
        task: Option<&Arc<TaskNode>>,
    ) -> AppResult<P2pSyncResultDto> {
        let manifest = self.get_or_fetch_guest_manifest().await?;
        let endpoint = {
            let guard = self.guest_sync_endpoint.read();
            let ep = guard.as_ref().ok_or_else(|| {
                AppError::Validation("尚未连接到支持环境同步的 MorphCraft 房主。".to_string())
            })?;
            GuestSyncEndpoint {
                socks5_addr: ep.socks5_addr,
                host_ipv4: ep.host_ipv4.clone(),
                scaffolding_port: ep.scaffolding_port,
            }
        };
        let fetcher = Arc::new(Socks5ChunkFetcher::new(endpoint));
        execute_p2p_environment_sync(
            db,
            &self.paths,
            net,
            locks,
            cf_api_key,
            &manifest,
            req,
            fetcher,
            is_instance_running,
            task,
            false,
        )
        .await
    }

    pub(super) async fn get_or_fetch_guest_manifest(&self) -> AppResult<RoomSyncManifest> {
        if let Some(cached) = self.cached_guest_manifest.read().clone() {
            return Ok(cached);
        }
        let (socks5_addr, host_ipv4, scaffolding_port) = {
            let guard = self.guest_sync_endpoint.read();
            let ep = guard.as_ref().ok_or_else(|| {
                AppError::Validation(
                    "房主尚未就绪或不支持 MorphCraft 环境同步（跨启动器房间可直接启动游戏进服）。"
                        .to_string(),
                )
            })?;
            (ep.socks5_addr, ep.host_ipv4.clone(), ep.scaffolding_port)
        };
        let stream = socks5_connect(socks5_addr, &host_ipv4, scaffolding_port).await?;
        let mut client = ScaffoldingClient::new(stream);
        let raw = client.fetch_room_manifest_raw().await?;
        let manifest: RoomSyncManifest = serde_json::from_slice(&raw)?;
        validate_room_manifest(&manifest)?;
        *self.cached_guest_manifest.write() = Some(manifest.clone());
        Ok(manifest)
    }

    pub async fn leave_room(&self) {
        let _lifecycle = self.lifecycle_lock.lock().await;
        self.leave_room_locked().await;
    }

    pub(super) async fn leave_room_locked(&self) {
        if let Some(tok) = self.live_cancel.lock().take() {
            tok.cancel();
        }
        let handle = self.active_room.lock().await.take();
        if let Some(h) = handle {
            h.cancel.cancel();
            if let Some(proxy) = h.guest_proxy.lock().await.take() {
                proxy.shutdown();
            }
            if let Some(daemon) = h.daemon.lock().await.take() {
                daemon.shutdown().await;
            }
        }
        *self.detected_host_lan.write() = None;
        *self.active_host_gate.write() = None;
        *self.active_scaffolding_state.write() = None;
        *self.cached_guest_manifest.write() = None;
        *self.guest_sync_endpoint.write() = None;
        self.manual_host_port.store(0, Ordering::Release);
        self.publish_state(P2pRoomStateDto::idle());
    }

    /// Synchronous shutdown hook invoked on `tauri::RunEvent::Exit`.
    pub fn shutdown_blocking(&self) {
        if let Some(tok) = self.live_cancel.lock().take() {
            tok.cancel();
        }
        if let Ok(mut guard) = self.active_room.try_lock()
            && let Some(h) = guard.take()
        {
            h.cancel.cancel();
            if let Ok(mut dguard) = h.daemon.try_lock()
                && let Some(mut daemon) = dguard.take()
            {
                daemon.shutdown_blocking_cleanup();
            }
        }
        let _ = cleanup_stale_orphaned_daemons(&self.paths);
    }

    pub(super) fn publish_error(&self, role: P2pRoomRole, message: String) {
        let mut st = self.get_state();
        st.role = role;
        st.phase = P2pRoomPhase::Error;
        st.error_message = Some(message);
        self.publish_state(st);
    }
}
