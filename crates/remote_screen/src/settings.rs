//! Remote Screen's settings: the `remoteScreen` group of WestPlay's `settings.json` (`westplay_host::settings`).
//! Off by default. Each value is read on its own: one that doesn't fit takes its default, the others kept.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

/// The port the server listens on.
pub const DEFAULT_PORT: u16 = 8765;
/// The frames' longer side at most, in pixels (the cab's 1280×720 goes out as 1024×576).
pub const DEFAULT_MAX_SIDE: u32 = 1024;
/// JPEG quality, 1 to 100.
pub const DEFAULT_QUALITY: u8 = 70;
/// Frames per second at most.
pub const DEFAULT_MAX_FPS: u32 = 30;

/// The limits a value is corrected into ([`Settings::sanitized`]).
const MAX_SIDE_RANGE: (u32, u32) = (160, 4096);
const QUALITY_RANGE: (u8, u8) = (10, 100);
const MAX_FPS_RANGE: (u32, u32) = (1, 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    #[serde(deserialize_with = "lenient")]
    pub enabled: bool,
    #[serde(deserialize_with = "lenient_port")]
    pub port: u16,
    #[serde(deserialize_with = "lenient_max_side")]
    pub max_side: u32,
    #[serde(deserialize_with = "lenient_quality")]
    pub quality: u8,
    #[serde(deserialize_with = "lenient_max_fps")]
    pub max_fps: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            max_side: DEFAULT_MAX_SIDE,
            quality: DEFAULT_QUALITY,
            max_fps: DEFAULT_MAX_FPS,
        }
    }
}

impl Settings {
    /// The settings with every value within its limits (port 0: the default port).
    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            port: if self.port == 0 { DEFAULT_PORT } else { self.port },
            max_side: self.max_side.clamp(MAX_SIDE_RANGE.0, MAX_SIDE_RANGE.1),
            quality: self.quality.clamp(QUALITY_RANGE.0, QUALITY_RANGE.1),
            max_fps: self.max_fps.clamp(MAX_FPS_RANGE.0, MAX_FPS_RANGE.1),
        }
    }
}

fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(deserializer: D) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(T::deserialize(value).unwrap_or_default())
}

fn or<'de, D: Deserializer<'de>, T: DeserializeOwned>(deserializer: D, default: T) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(T::deserialize(value).unwrap_or(default))
}

fn lenient_port<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    or(deserializer, DEFAULT_PORT)
}

fn lenient_max_side<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    or(deserializer, DEFAULT_MAX_SIDE)
}

fn lenient_quality<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    or(deserializer, DEFAULT_QUALITY)
}

fn lenient_max_fps<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    or(deserializer, DEFAULT_MAX_FPS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_on_port_8765_by_default() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, Settings::default());
        assert!(!settings.enabled);
        assert_eq!(settings.port, 8765);
        assert_eq!((settings.max_side, settings.quality, settings.max_fps), (1024, 70, 30));
    }

    #[test]
    fn a_bad_value_takes_its_default_without_losing_the_others() {
        let settings: Settings =
            serde_json::from_str(r#"{"enabled": true, "port": 70000, "quality": "high", "maxFps": 15}"#).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.port, DEFAULT_PORT);
        assert_eq!(settings.quality, DEFAULT_QUALITY);
        assert_eq!(settings.max_fps, 15);
    }

    #[test]
    fn values_are_kept_within_their_limits() {
        let settings = Settings { enabled: true, port: 0, max_side: 10, quality: 0, max_fps: 500 }.sanitized();
        assert_eq!(settings, Settings { enabled: true, port: DEFAULT_PORT, max_side: 160, quality: 10, max_fps: 60 });
    }

    #[test]
    fn round_trips_in_camel_case() {
        let settings = Settings { enabled: true, port: 9000, max_side: 800, quality: 60, max_fps: 20 };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("\"maxSide\":800"), "{json}");
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
    }
}
