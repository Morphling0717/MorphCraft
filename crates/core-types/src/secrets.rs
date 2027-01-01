use serde::{Deserialize, Serialize};
use specta::Type;
use zeroize::Zeroizing;

/// Compile-time / runtime public client credential resolver (PCL `ModSecret` zero-key repo pattern).
///
/// Security boundary note:
/// Any identifier compiled into a public desktop binary can be extracted via reverse engineering
/// and is therefore treated as public client configuration rather than a cryptographic secret.
/// - Source repository stays 100% blank (no hardcoded keys).
/// - Official CI or local `.env.local` (ignored by Git) injects values via `option_env!`.
/// - Runtime Geek Mode overrides (stored in OS Keyring / encrypted store) take highest precedence.
/// - Without a CurseForge API key, MorphCraft seamlessly uses the key-free `MCIM` mirror.
#[derive(Default)]
pub struct AppSecrets {
    runtime_ms_client_id: Option<Zeroizing<String>>,
    runtime_curseforge_api_key: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for AppSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppSecrets")
            .field(
                "runtime_ms_client_id",
                &self.runtime_ms_client_id.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "runtime_curseforge_api_key",
                &self
                    .runtime_curseforge_api_key
                    .as_ref()
                    .map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CredentialStatusSummary {
    pub ms_client_id_source: CredentialSource,
    pub curseforge_key_source: CredentialSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CredentialSource {
    RuntimeOverride,
    BuildTimeEmbedded,
    Unconfigured,
}

impl AppSecrets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_runtime_ms_client_id(&mut self, value: Option<String>) {
        self.runtime_ms_client_id = value
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(Zeroizing::new);
    }

    pub fn set_runtime_curseforge_api_key(&mut self, value: Option<String>) {
        self.runtime_curseforge_api_key = value
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(Zeroizing::new);
    }

    /// Priority: Runtime Geek Override > Compile-time `MORPHCRAFT_MS_CLIENT_ID` > `None`.
    pub fn ms_client_id(&self) -> Option<&str> {
        self.runtime_ms_client_id
            .as_deref()
            .map(String::as_str)
            .or_else(|| option_env!("MORPHCRAFT_MS_CLIENT_ID").filter(|s| !s.trim().is_empty()))
    }

    /// Priority: Runtime Geek Override > Compile-time `MORPHCRAFT_CURSEFORGE_API_KEY` > `None`.
    pub fn curseforge_api_key(&self) -> Option<&str> {
        self.runtime_curseforge_api_key
            .as_deref()
            .map(String::as_str)
            .or_else(|| {
                option_env!("MORPHCRAFT_CURSEFORGE_API_KEY").filter(|s| !s.trim().is_empty())
            })
    }

    /// Returns safe, redacted source metadata suitable for displaying in UI diagnostics.
    pub fn status_summary(&self) -> CredentialStatusSummary {
        let ms_client_id_source = if self.runtime_ms_client_id.is_some() {
            CredentialSource::RuntimeOverride
        } else if option_env!("MORPHCRAFT_MS_CLIENT_ID")
            .filter(|s| !s.trim().is_empty())
            .is_some()
        {
            CredentialSource::BuildTimeEmbedded
        } else {
            CredentialSource::Unconfigured
        };

        let curseforge_key_source = if self.runtime_curseforge_api_key.is_some() {
            CredentialSource::RuntimeOverride
        } else if option_env!("MORPHCRAFT_CURSEFORGE_API_KEY")
            .filter(|s| !s.trim().is_empty())
            .is_some()
        {
            CredentialSource::BuildTimeEmbedded
        } else {
            CredentialSource::Unconfigured
        };

        CredentialStatusSummary {
            ms_client_id_source,
            curseforge_key_source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_override_beats_build_env_and_strips_blank() {
        let mut secrets = AppSecrets::new();
        secrets.set_runtime_ms_client_id(Some("   ".to_string()));
        assert_ne!(
            secrets.status_summary().ms_client_id_source,
            CredentialSource::RuntimeOverride
        );

        secrets.set_runtime_ms_client_id(Some("  custom-client-id  ".to_string()));
        assert_eq!(secrets.ms_client_id(), Some("custom-client-id"));
        assert_eq!(
            secrets.status_summary().ms_client_id_source,
            CredentialSource::RuntimeOverride
        );

        secrets.set_runtime_curseforge_api_key(Some("cf-test-key".to_string()));
        assert_eq!(secrets.curseforge_api_key(), Some("cf-test-key"));
        let dbg = format!("{secrets:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("custom-client-id"));
        assert!(!dbg.contains("cf-test-key"));
    }
}
