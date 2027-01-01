use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    pub models_dir: Option<String>,
    pub layout_model_path: String,
    pub detection_model_path: String,
    pub ocr_model_path: String,
    pub ocr_dict_path: String,
    pub dpi_layout: u32,
    pub dpi_preview: u32,
    pub dpi_ocr: u32,
    pub layout_score_threshold: f32,
    pub ocr_box_threshold: f32,
    pub low_confidence_threshold: f32,
    pub lazy_unload_ocr: bool,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            models_dir: None,
            layout_model_path: "layout/pp_doclayout_s.onnx".to_string(),
            detection_model_path: "detection/pp_ocrv5_det.onnx".to_string(),
            ocr_model_path: "recognition/pp_ocrv5_rec.onnx".to_string(),
            ocr_dict_path: "recognition/ppocr_keys.txt".to_string(),
            dpi_layout: 96,
            dpi_preview: 150,
            dpi_ocr: 192,
            layout_score_threshold: 0.35,
            ocr_box_threshold: 0.50,
            low_confidence_threshold: 0.75,
            lazy_unload_ocr: true,
        }
    }
}

impl ModelConfig {
    /// Resolves the base models directory in priority order:
    /// 1. Explicit `models_dir` in config
    /// 2. `PDF_AGENT_MODELS_DIR` or `PPT_AGENT_MODELS_DIR` environment variable
    /// 3. OS standard application data directory (if present on disk)
    /// 4. Local `./models` workspace fallback
    pub fn resolve_models_dir(&self) -> PathBuf {
        if let Some(path) = self.explicit_dir() {
            return path;
        }
        Self::platform_app_models_dir()
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(|| PathBuf::from("models"))
    }

    pub fn download_dir(&self) -> PathBuf {
        self.explicit_dir()
            .or_else(Self::platform_app_models_dir)
            .unwrap_or_else(|| PathBuf::from("models"))
    }

    fn explicit_dir(&self) -> Option<PathBuf> {
        if let Some(ref custom) = self.models_dir {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed));
            }
        }

        for env_key in ["PDF_AGENT_MODELS_DIR", "PPT_AGENT_MODELS_DIR"] {
            if let Ok(val) = std::env::var(env_key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(PathBuf::from(trimmed));
                }
            }
        }
        None
    }

    pub fn platform_app_models_dir() -> Option<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            std::env::var_os("HOME").map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("pdf-agent-rust")
                    .join("models")
            })
        }
        #[cfg(target_os = "windows")]
        {
            std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("APPDATA"))
                .map(|base| PathBuf::from(base).join("pdf-agent-rust").join("models"))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
                Some(PathBuf::from(xdg).join("pdf-agent-rust").join("models"))
            } else {
                std::env::var_os("HOME").map(|home| {
                    PathBuf::from(home)
                        .join(".local")
                        .join("share")
                        .join("pdf-agent-rust")
                        .join("models")
                })
            }
        }
    }

    pub fn layout_candidates(&self) -> Vec<PathBuf> {
        self.build_candidates(
            &self.layout_model_path,
            &[
                "layout/pp_doclayout_s.onnx",
                "layout/pp_doclayout.onnx",
                "layout/model.onnx",
            ],
        )
    }

    pub fn detection_candidates(&self) -> Vec<PathBuf> {
        self.build_candidates(
            &self.detection_model_path,
            &["detection/pp_ocrv5_det.onnx", "detection/model.onnx"],
        )
    }

    pub fn recognition_candidates(&self) -> Vec<PathBuf> {
        self.build_candidates(
            &self.ocr_model_path,
            &["recognition/pp_ocrv5_rec.onnx", "recognition/model.onnx"],
        )
    }

    pub fn dict_candidates(&self) -> Vec<PathBuf> {
        self.build_candidates(
            &self.ocr_dict_path,
            &["recognition/ppocr_keys.txt", "recognition/keys.txt"],
        )
    }

    fn build_candidates(&self, configured: &str, fallbacks: &[&str]) -> Vec<PathBuf> {
        let base = self.resolve_models_dir();
        let mut out = Vec::new();

        let cfg_path = PathBuf::from(configured);
        if cfg_path.is_absolute() {
            out.push(cfg_path);
        } else {
            let stripped = configured.strip_prefix("models/").unwrap_or(configured);
            out.push(base.join(stripped));
            if self.explicit_dir().is_none() && base != std::path::Path::new("models") {
                out.push(PathBuf::from("models").join(stripped));
            }
        }

        for rel in fallbacks {
            let p = base.join(rel);
            if !out.contains(&p) {
                out.push(p);
            }
            let local_p = PathBuf::from("models").join(rel);
            if self.explicit_dir().is_none() && !out.contains(&local_p) {
                out.push(local_p);
            }
        }

        // Older Surya exports use this generic filename but have incompatible
        // SegFormer inputs and outputs. Keep explicit custom filenames usable.
        out.retain(|path| {
            if !path.ends_with("model.onnx") || !path.is_file() {
                return true;
            }
            let config = std::fs::read(path.with_file_name("config.json"))
                .ok()
                .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok());
            !config.is_some_and(|json| json["model_type"] == "segformer")
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_obsolete_segformer_exports() {
        let base = std::env::temp_dir().join(format!("pdf-agent-legacy-{}", std::process::id()));
        let layout = base.join("layout");
        std::fs::create_dir(&base).unwrap();
        std::fs::create_dir(&layout).unwrap();
        std::fs::write(layout.join("config.json"), r#"{"model_type":"segformer"}"#).unwrap();
        let legacy = layout.join("model.onnx");
        std::fs::write(&legacy, b"obsolete").unwrap();
        let cfg = ModelConfig {
            models_dir: Some(base.to_string_lossy().into_owned()),
            ..Default::default()
        };
        assert!(!cfg.layout_candidates().contains(&legacy));
        std::fs::remove_file(legacy).unwrap();
        std::fs::remove_file(layout.join("config.json")).unwrap();
        std::fs::remove_dir(layout).unwrap();
        std::fs::remove_dir(base).unwrap();
    }

    #[test]
    fn test_model_config_candidates() {
        let base = PathBuf::from("custom_models");
        let cfg = ModelConfig {
            models_dir: Some(base.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let candidates = cfg.layout_candidates();
        assert_eq!(cfg.download_dir(), base);
        assert!(candidates.iter().all(|path| path.starts_with(&base)));
        assert_eq!(candidates[0], base.join("layout/pp_doclayout_s.onnx"));
        assert!(candidates.contains(&base.join("layout/pp_doclayout.onnx")));
        assert!(candidates.contains(&base.join("layout/model.onnx")));
    }
}
