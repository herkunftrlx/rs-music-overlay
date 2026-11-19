use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_MARGIN_PX: i32 = 16_384;
const CONFIG_FILENAME: &str = "MusicOverlayConfig.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Adaptive,
    DarkGlass,
    Sunset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScalePreset {
    Small,
    Medium,
    Large,
}

impl ScalePreset {
    pub fn factor(self) -> f32 {
        match self {
            Self::Small => 0.85,
            Self::Medium => 1.0,
            Self::Large => 1.2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceFilter {
    AllMedia,
    SpotifyOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub margin_right: i32,
    pub margin_top: i32,
    pub auto_hide_on_pause: bool,
    pub source_filter: SourceFilter,
    pub theme: ThemeMode,
    pub scale: ScalePreset,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            margin_right: 20,
            margin_top: 20,
            auto_hide_on_pause: true,
            source_filter: SourceFilter::AllMedia,
            theme: ThemeMode::Adaptive,
            scale: ScalePreset::Medium,
        }
    }
}

impl OverlayConfig {
    pub fn sanitized(mut self) -> Self {
        self.margin_right = self.margin_right.clamp(0, MAX_MARGIN_PX);
        self.margin_top = self.margin_top.clamp(0, MAX_MARGIN_PX);
        self
    }

    pub fn from_json_or_default(raw: &str) -> Self {
        serde_json::from_str::<Self>(raw)
            .unwrap_or_default()
            .sanitized()
    }

    pub fn load_from_path(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => Self::from_json_or_default(&raw),
            Err(_) => Self::default(),
        }
    }

    pub fn save_atomic(&self, path: &Path) -> std::io::Result<()> {
        let sanitized = self.clone().sanitized();
        let json = serde_json::to_string_pretty(&sanitized)
            .map_err(std::io::Error::other)?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let tmp_path = temp_path_for(path);
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
        }
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        Ok(())
    }

    pub fn default_config_path() -> PathBuf {
        if let Ok(exe) = env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let candidate = dir.join(CONFIG_FILENAME);
            if candidate.exists() {
                return candidate;
            }
            let local = PathBuf::from(CONFIG_FILENAME);
            if local.exists() {
                return local;
            }
            return candidate;
        }
        PathBuf::from(CONFIG_FILENAME)
    }
}

fn temp_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let cfg = OverlayConfig::default();
        assert_eq!(cfg.margin_right, 20);
        assert_eq!(cfg.margin_top, 20);
        assert!(cfg.auto_hide_on_pause);
        assert_eq!(cfg.source_filter, SourceFilter::AllMedia);
        assert_eq!(cfg.theme, ThemeMode::Adaptive);
        assert_eq!(cfg.scale, ScalePreset::Medium);
        assert!((ScalePreset::Small.factor() - 0.85).abs() < 1e-6);
        assert!((ScalePreset::Medium.factor() - 1.0).abs() < 1e-6);
        assert!((ScalePreset::Large.factor() - 1.2).abs() < 1e-6);
    }

    #[test]
    fn corrupt_or_partial_json_falls_back_cleanly() {
        let corrupt = OverlayConfig::from_json_or_default("{not valid json");
        assert_eq!(corrupt, OverlayConfig::default());

        let partial = OverlayConfig::from_json_or_default(r#"{"theme":"Sunset","margin_right":-9999}"#);
        assert_eq!(partial.theme, ThemeMode::Sunset);
        assert_eq!(partial.margin_right, 0);
        assert_eq!(partial.margin_top, 20);
        assert!(partial.auto_hide_on_pause);
    }

    #[test]
    fn atomic_save_and_reload_round_trips_without_leaving_temp_file() {
        let dir = std::env::temp_dir().join(format!("rs_music_cfg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MusicOverlayConfig.json");

        let cfg = OverlayConfig {
            margin_right: 42,
            margin_top: 18,
            auto_hide_on_pause: false,
            source_filter: SourceFilter::SpotifyOnly,
            theme: ThemeMode::DarkGlass,
            scale: ScalePreset::Large,
        };
        cfg.save_atomic(&path).unwrap();
        let loaded = OverlayConfig::load_from_path(&path);
        assert_eq!(loaded, cfg);
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
