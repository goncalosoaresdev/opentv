use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Laravel-style `config/tv.toml` settings for display, anti-rot caches, and phone companion.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct TvConfig {
    pub display: DisplayConfig,
    pub cache: CacheConfig,
    pub companion: CompanionConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub virtual_width: f32,
    pub virtual_height: f32,
    pub target_fps: u32,
    pub overscan_safe_area: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheConfig {
    pub max_vram_mb: usize,
    pub max_disk_cache_mb: usize,
    pub max_concurrent_decodes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanionConfig {
    pub enabled: bool,
    pub port: u16,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            virtual_width: 1920.0,
            virtual_height: 1080.0,
            target_fps: 60,
            overscan_safe_area: true,
        }
    }
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_vram_mb: 96,
            max_disk_cache_mb: 256,
            max_concurrent_decodes: 2,
        }
    }
}

impl Default for CompanionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: 8787,
        }
    }
}

impl TvConfig {
    /// Load `config/tv.toml` if present; otherwise return sensible TV defaults.
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let p = path.as_ref();
        match fs::read_to_string(p) {
            Ok(raw) => toml::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }
}
