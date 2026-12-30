//! `core-p2p`: Zero-admin `EasyTier (no-tun)` P2P multiplayer, 100% cross-launcher
//! `Scaffolding-MC` interoperability (HMCL Terracotta / PCL2 CE), multi-NIC Minecraft LAN
//! discovery & injection, and 5-gate zero-trust room environment differential synchronization.

#![warn(clippy::large_futures)]

pub mod lan;
pub mod nodes;
pub mod room_code;
pub mod runtime;
pub mod scaffolding;
pub mod session;
pub mod sync;
pub mod tunnel;

pub use lan::{
    DetectedLanWorld, GuestLanProxy, MC_LAN_MULTICAST_V4, MC_LAN_MULTICAST_V6, MC_LAN_PORT,
    filter_detected_lan_beacon, format_lan_beacon, parse_lan_beacon, spawn_lan_detector,
};
pub use nodes::{
    BUILTIN_EASYTIER_PUBLIC_NODES, FALLBACK_TERRACOTTA_NODES, P2P_CUSTOM_EASYTIER_PATH_KEY,
    P2P_CUSTOM_NODES_KEY, P2pNodeEndpointDto, P2pNodeSource, P2pSettingsDto,
    collect_bootstrap_nodes, get_p2p_settings, save_p2p_settings, validate_p2p_node_url,
};
pub use room_code::{
    ParsedRoomCode, ROOM_CODE_ALPHABET, ROOM_CODE_PREFIX, generate_room_code, parse_room_code,
    redact_room_code_for_log,
};
pub use runtime::{
    EASYTIER_ARTIFACTS, EASYTIER_VERSION, EasyTierArtifactSpec, P2pRuntimeStatusDto,
    ResolvedEasyTierBinaries, build_easytier_download_candidates, cleanup_stale_orphaned_daemons,
    get_runtime_status, import_local_easytier_archive, prepare_easytier_runtime,
};
pub use scaffolding::{
    BlobChunkRequest, HostSyncProvider, KIND_PING, KIND_PLAYER_EASYTIER_ID, KIND_PLAYER_PING,
    KIND_PLAYER_PROFILES_LIST, KIND_PROTOCOLS, KIND_SERVER_PORT, MAX_BLOB_CHUNK_BYTES,
    MAX_EXTENDED_FRAME_BYTES, MAX_STANDARD_FRAME_BYTES, PLAYER_HEARTBEAT_INTERVAL,
    PLAYER_RECONNECT_GRACE, PROTO_BLOB_CHUNK_V1, PROTO_ROOM_MANIFEST_V1, PlayerPingPayload,
    STATUS_BAD_REQUEST, STATUS_FORBIDDEN, STATUS_NOT_FOUND, STATUS_OK,
    STATUS_SERVER_PORT_NOT_READY, STATUS_UNSUPPORTED, ScaffoldingClient, ScaffoldingPlayerProfile,
    ScaffoldingServer, ScaffoldingServerState,
};
pub use session::{
    CreateHostRoomReq, P2pRoomManager, P2pRoomPhase, P2pRoomPlayerDto, P2pRoomRole, P2pRoomStateDto,
};
pub use sync::{
    BoxChunkFuture, ExecuteP2pSyncReq, HostFileSyncProvider, MAX_MANIFEST_FILES,
    MAX_SINGLE_FILE_BYTES, MAX_TOTAL_SYNC_BYTES, P2pChunkFetcher, P2pSyncPreviewDto,
    P2pSyncResultDto, ROOM_MANIFEST_SCHEMA_VERSION, RoomComponentSpec, RoomSyncFileEntry,
    RoomSyncManifest, SyncPathDomain, UnverifiedCustomJarDto,
    assert_no_case_insensitive_or_prefix_collisions, build_host_room_manifest,
    compute_manifest_fingerprint, ensure_no_symlink_along_ancestors, execute_p2p_environment_sync,
    preview_p2p_environment_sync, validate_p2p_sync_relative_path, validate_room_manifest,
};
pub use tunnel::{
    DiscoveredHostEndpoint, EasyTierDaemon, EasyTierPeerInfo, EasyTierRoleConfig,
    HOST_HOSTNAME_PREFIX, HOST_VIRTUAL_IPV4, HostMcGate, PeerConnectionKind, build_easytier_toml,
    find_scaffolding_host_peer, parse_easytier_peers_output, query_easytier_peers, socks5_connect,
};
