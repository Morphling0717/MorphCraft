use core_db::{AccountRow, Database};
use core_types::{AppError, AppResult, unix_timestamp_ms};
use md5::{Digest as _, Md5};
use uuid::Uuid;

/// Standard Minecraft offline UUID v3 formula: `UUID.nameUUIDFromBytes("OfflinePlayer:" + username)`.
/// Returns compact 32-char lowercase hex (compatible with `--uuid` across 1.7.10 ~ 26.x).
pub fn offline_player_uuid_hex(username: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(b"OfflinePlayer:");
    hasher.update(username.as_bytes());
    let mut bytes: [u8; 16] = hasher.finalize().into();
    // RFC 4122 Version 3 + Variant 1 bitmasks
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    hex::encode(bytes)
}

pub async fn create_offline_account(
    db: &Database,
    username: &str,
    custom_uuid: Option<&str>,
) -> AppResult<AccountRow> {
    let clean_name = username.trim();
    let char_len = clean_name.chars().count();
    if char_len == 0 || char_len > 16 || clean_name.chars().any(char::is_control) {
        return Err(AppError::Validation(
            "离线角色名长度须在 1~16 个字符之间，且不能包含控制字符".to_string(),
        ));
    }

    let uuid = match custom_uuid.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let stripped = raw.replace('-', "").to_ascii_lowercase();
            if stripped.len() != 32 || !stripped.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(AppError::Validation(
                    "自定义 UUID 必须是 32 位十六进制字符（可含连字符）".to_string(),
                ));
            }
            stripped
        }
        None => offline_player_uuid_hex(clean_name),
    };

    let existing = db.find_account_by_identity("offline", &uuid, None).await?;
    let row = AccountRow {
        id: existing
            .as_ref()
            .map(|e| e.id.clone())
            .unwrap_or_else(|| Uuid::now_v7().to_string()),
        account_type: "offline".to_string(),
        username: clean_name.to_string(),
        uuid,
        login_identifier: None,
        yggdrasil_api_root: None,
        skin_cache_path: existing.as_ref().and_then(|e| e.skin_cache_path.clone()),
        offline_skin_json: existing.as_ref().and_then(|e| e.offline_skin_json.clone()),
        is_default: true,
        created_at: existing
            .as_ref()
            .map(|e| e.created_at)
            .unwrap_or_else(|| unix_timestamp_ms() as i64),
    };

    db.upsert_account(&row).await?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_standard_mojang_offline_uuid_v3_vector() {
        // Known Mojang/Java UUID.nameUUIDFromBytes("OfflinePlayer:Steve") = 5627dd98-e6be-3c21-b8a8-e92344183641
        assert_eq!(
            offline_player_uuid_hex("Steve"),
            "5627dd98e6be3c21b8a8e92344183641"
        );
    }
}
