use std::time::{Duration, Instant};

use core_auth::microsoft::{
    diagnose_xsts_error, parse_xsts_error_code, poll_and_complete_microsoft_login,
    response_has_java_mc_license,
};
use core_auth::vault::CredentialVault;
use core_db::Database;
use core_net::{MirrorPreference, NetClient};
use core_types::{AppError, LaunchStorageMode, NetworkProxyConfig, ProxyMode};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn poll_microsoft_login_cancels_immediately_when_token_fires() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Database::connect_and_migrate(&dir.path().join("db.sqlite"), &dir.path().join("b"))
        .await
        .expect("db");
    let vault = CredentialVault::new(LaunchStorageMode::Portable, dir.path().to_path_buf());
    let net = NetClient::new(
        &NetworkProxyConfig {
            mode: ProxyMode::Direct,
            url: None,
        },
        MirrorPreference::SmartDomestic,
        4,
    )
    .expect("net");

    let token = CancellationToken::new();
    let token_cancel = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        token_cancel.cancel();
    });

    let started = Instant::now();
    let res = poll_and_complete_microsoft_login(
        &net,
        &db,
        &vault,
        "00000000-0000-0000-0000-000000000000",
        "dummy-device-code",
        30,
        600,
        token,
    )
    .await;

    assert!(matches!(res, Err(AppError::Canceled)));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "cancellation took {:?}, expected immediate abort",
        started.elapsed()
    );
}

#[test]
fn microsoft_license_check_rejects_bedrock_only_entitlement() {
    let bedrock_only = r#"{"items":[{"name":"game_minecraft_bedrock","signature":"abc"},{"name":"product_minecraft_dungeons","signature":"def"}]}"#;
    assert!(
        !response_has_java_mc_license(bedrock_only),
        "Bedrock/Dungeons-only entitlements must NOT pass Java license check"
    );

    let java_game = r#"{"items":[{"name":"game_minecraft","signature":"sig"}]}"#;
    assert!(response_has_java_mc_license(java_game));

    let java_product = r#"{"items":[{"name":"product_minecraft","signature":"sig"}]}"#;
    assert!(response_has_java_mc_license(java_product));

    // Verify string and integer XErr parsing + XSTS diagnostics
    let err_str = parse_xsts_error_code(r#"{"XErr":"2148916227"}"#);
    assert_eq!(err_str, Some(2148916227));
    assert!(diagnose_xsts_error(err_str).contains("封禁"));

    let err_num = parse_xsts_error_code(r#"{"XErr":2148916262}"#);
    assert_eq!(err_num, Some(2148916262));
    assert!(diagnose_xsts_error(err_num).contains("临时锁定"));
}

#[tokio::test]
async fn credential_vault_async_roundtrips_on_single_thread_runtime() {
    let dir = tempfile::tempdir().expect("tempdir");
    let vault = CredentialVault::new(LaunchStorageMode::Portable, dir.path().to_path_buf());
    vault
        .set_secret_async("ms_tokens:st", "secret-single-thread")
        .await
        .expect("set_secret_async");
    let val = vault
        .get_secret_async("ms_tokens:st")
        .await
        .expect("get_secret_async")
        .expect("present");
    assert_eq!(val.as_str(), "secret-single-thread");
    vault
        .delete_secret_async("ms_tokens:st")
        .await
        .expect("delete_secret_async");
    assert!(
        vault
            .get_secret_async("ms_tokens:st")
            .await
            .expect("get after delete")
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn credential_vault_async_uses_block_in_place_on_multi_thread_runtime() {
    let dir = tempfile::tempdir().expect("tempdir");
    let vault = CredentialVault::new(LaunchStorageMode::Portable, dir.path().to_path_buf());
    vault
        .set_secret_async("ms_tokens:mt", "secret-multi-thread")
        .await
        .expect("set_secret_async");
    let val = vault
        .get_secret_async("ms_tokens:mt")
        .await
        .expect("get_secret_async")
        .expect("present");
    assert_eq!(val.as_str(), "secret-multi-thread");
    vault
        .delete_secret_async("ms_tokens:mt")
        .await
        .expect("delete_secret_async");
    assert!(
        vault
            .get_secret_async("ms_tokens:mt")
            .await
            .expect("get after delete")
            .is_none()
    );
}
