use serde::{Deserialize, Serialize};
use specta::Type;

/// JavaScript `Number.MAX_SAFE_INTEGER` (2^53 - 1 = 9,007,199,254,740,991).
/// Covers file sizes up to ~9 PB, Unix millisecond timestamps up to year 287,000,
/// and 20Hz monotonic task bus sequences for > 14,000 years without precision loss.
pub const JS_MAX_SAFE_INTEGER: u64 = (1u64 << 53) - 1;

/// A 53-bit safe unsigned integer for crossing Tauri's JSON IPC boundary.
///
/// Tauri v2 serializes Command & Channel payloads through `serde_json` -> WebView `JSON.parse`,
/// which always yields a runtime JS `number`. Exporting `u32` as the Specta representation
/// guarantees a non-nullable TypeScript `number` (avoiding `f64`'s `number | null` NaN union),
/// while `serde` still serializes the full 53-bit `u64` integer up to `JS_MAX_SAFE_INTEGER`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Type)]
#[serde(transparent)]
pub struct SafeJsUint(#[specta(type = u32)] u64);

impl<'de> Deserialize<'de> for SafeJsUint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let val = u64::deserialize(deserializer)?;
        Self::new(val).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "SafeJsUint value {val} exceeds JS Number.MAX_SAFE_INTEGER ({JS_MAX_SAFE_INTEGER})"
            ))
        })
    }
}

impl SafeJsUint {
    pub const ZERO: Self = Self(0);

    /// Creates a `SafeJsUint`, returning `None` if `val` exceeds `JS_MAX_SAFE_INTEGER`.
    #[inline]
    pub const fn new(val: u64) -> Option<Self> {
        if val <= JS_MAX_SAFE_INTEGER {
            Some(Self(val))
        } else {
            None
        }
    }

    /// Creates a `SafeJsUint`, clamping values above `JS_MAX_SAFE_INTEGER`.
    #[inline]
    pub const fn new_saturating(val: u64) -> Self {
        if val > JS_MAX_SAFE_INTEGER {
            Self(JS_MAX_SAFE_INTEGER)
        } else {
            Self(val)
        }
    }

    #[inline]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl From<u32> for SafeJsUint {
    #[inline]
    fn from(value: u32) -> Self {
        Self(u64::from(value))
    }
}

impl TryFrom<u64> for SafeJsUint {
    type Error = &'static str;

    #[inline]
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("value exceeds JS Number.MAX_SAFE_INTEGER (2^53 - 1)")
    }
}

impl From<usize> for SafeJsUint {
    #[inline]
    fn from(value: usize) -> Self {
        Self::new_saturating(value as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_js_uint_bounds() {
        assert_eq!(SafeJsUint::new(0).map(SafeJsUint::get), Some(0));
        assert_eq!(
            SafeJsUint::new(JS_MAX_SAFE_INTEGER).map(SafeJsUint::get),
            Some(JS_MAX_SAFE_INTEGER)
        );
        assert!(SafeJsUint::new(JS_MAX_SAFE_INTEGER + 1).is_none());
        assert_eq!(
            SafeJsUint::new_saturating(u64::MAX).get(),
            JS_MAX_SAFE_INTEGER
        );
    }

    #[test]
    fn safe_js_uint_serializes_as_plain_json_number() {
        let val = SafeJsUint::new_saturating(42_000_000_000);
        let json = serde_json::to_string(&val).expect("serialize");
        assert_eq!(json, "42000000000");
        let back: SafeJsUint = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, val);
    }
}
