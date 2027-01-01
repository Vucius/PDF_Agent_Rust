use pdf_agent_core::config::PipelineConfig;
use pdf_agent_storage::repositories::{DocumentRecord, DocumentRepository, JobRecord, JobRepository};
use pdf_agent_storage::DbConnection;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const KEY_OCR_MODE: &str = "pipeline.ocr_mode";
const KEY_OUTPUT_FORMAT: &str = "pipeline.output_format";
const KEY_PAGE_RANGE: &str = "pipeline.page_range_spec";
const KEY_LLM_PROVIDER: &str = "llm.provider";
const KEY_LLM_MODEL: &str = "llm.model_name";
const KEY_LLM_BASE_URL: &str = "llm.base_url";
const KEY_LLM_DAILY_LIMIT: &str = "llm.daily_limit";
const KEY_MODELS_DIR: &str = "models.models_dir";
const KEY_WINDOW_WIDTH: &str = "window.width";
const KEY_WINDOW_HEIGHT: &str = "window.height";

pub fn load_window_size() -> (f32, f32) {
    let Ok(db) = DbConnection::open_default() else {
        return (1280.0, 840.0);
    };
    let w = db
        .get_setting(KEY_WINDOW_WIDTH)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(1280.0)
        .clamp(800.0, 3840.0);
    let h = db
        .get_setting(KEY_WINDOW_HEIGHT)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(840.0)
        .clamp(600.0, 2160.0);
    (w, h)
}

pub fn save_window_size(width: u32, height: u32) {
    if width < 600 || height < 400 {
        return;
    }
    if let Ok(db) = DbConnection::open_default() {
        let _ = db.set_setting(KEY_WINDOW_WIDTH, &width.to_string());
        let _ = db.set_setting(KEY_WINDOW_HEIGHT, &height.to_string());
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeReadiness {
    pub pdfium_ready: bool,
    pub models_dir: PathBuf,
    pub layout_ready: bool,
    pub detection_ready: bool,
    pub recognition_ready: bool,
    pub dict_ready: bool,
}

impl RuntimeReadiness {
    pub fn warning(&self) -> Option<&'static str> {
        if !self.pdfium_ready {
            Some("PDFium unavailable. OCR and preview disabled. On Windows use Start-PDF-Agent.cmd.")
        } else if !(self.layout_ready && self.detection_ready && self.recognition_ready && self.dict_ready) {
            Some("Missing layout or OCR assets. Open Settings to download and verify models.")
        } else {
            None
        }
    }

    pub fn probe(config: &PipelineConfig) -> Self {
        let models_dir = config.models.resolve_models_dir();
        let layout_ready = config.models.layout_candidates().iter().any(|p| p.exists());
        let detection_ready = config.models.detection_candidates().iter().any(|p| p.exists());
        let recognition_ready = config.models.recognition_candidates().iter().any(|p| p.exists());
        let dict_ready = config.models.dict_candidates().iter().any(|p| p.exists());

        Self {
            pdfium_ready: pdf_agent_pdf::is_pdfium_available(),
            models_dir,
            layout_ready,
            detection_ready,
            recognition_ready,
            dict_ready,
        }
    }
}

pub fn load_persisted_config() -> PipelineConfig {
    match DbConnection::open_default() {
        Ok(db) => load_config_from_db(&db),
        Err(_) => PipelineConfig::default(),
    }
}

pub fn load_config_from_db(db: &DbConnection) -> PipelineConfig {
    let mut cfg = PipelineConfig::default();

    if let Ok(Some(v)) = db.get_setting(KEY_OCR_MODE) {
        if !v.trim().is_empty() {
            cfg.ocr_mode = v;
        }
    }
    if let Ok(Some(v)) = db.get_setting(KEY_OUTPUT_FORMAT) {
        if !v.trim().is_empty() {
            cfg.output_format = v;
        }
    }
    if let Ok(Some(v)) = db.get_setting(KEY_PAGE_RANGE) {
        if !v.trim().is_empty() {
            cfg.page_range_spec = v;
        }
    }
    if let Ok(Some(v)) = db.get_setting(KEY_LLM_PROVIDER) {
        if !v.trim().is_empty() {
            cfg.llm.provider = v;
        }
    }
    if let Ok(Some(v)) = db.get_setting(KEY_LLM_MODEL) {
        if !v.trim().is_empty() {
            cfg.llm.model_name = v;
        }
    }
    if let Ok(Some(v)) = db.get_setting(KEY_LLM_BASE_URL) {
        if !v.trim().is_empty() {
            cfg.llm.base_url = v;
        }
    }
    if let Ok(Some(v)) = db.get_setting(KEY_LLM_DAILY_LIMIT) {
        if let Ok(parsed) = v.trim().parse::<i64>() {
            cfg.llm.daily_limit = parsed;
        }
    }
    if let Ok(Some(v)) = db.get_setting(KEY_MODELS_DIR) {
        let trimmed = v.trim();
        cfg.models.models_dir = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }

    cfg
}

pub fn save_config_to_db(db: &DbConnection, config: &PipelineConfig) -> Result<(), String> {
    let pairs = [
        (KEY_OCR_MODE, config.ocr_mode.as_str()),
        (KEY_OUTPUT_FORMAT, config.output_format.as_str()),
        (KEY_PAGE_RANGE, config.page_range_spec.as_str()),
        (KEY_LLM_PROVIDER, config.llm.provider.as_str()),
        (KEY_LLM_MODEL, config.llm.model_name.as_str()),
        (KEY_LLM_BASE_URL, config.llm.base_url.as_str()),
    ];

    for (k, v) in pairs {
        db.set_setting(k, v).map_err(|e| e.to_string())?;
    }
    db.set_setting(KEY_LLM_DAILY_LIMIT, &config.llm.daily_limit.to_string())
        .map_err(|e| e.to_string())?;
    db.set_setting(
        KEY_MODELS_DIR,
        config.models.models_dir.as_deref().unwrap_or(""),
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

/// Persists non-secret pipeline settings into SQLite and stores the API key exclusively
/// in the operating system keyring.
pub fn save_settings_cmd(config: &PipelineConfig, api_key: &str) -> Result<(), String> {
    if !api_key.is_empty() {
        let _ = pdf_agent_storage::KeyringStore::new().set_api_key(&config.llm.provider, api_key);
    }

    let db = DbConnection::open_default().map_err(|e| e.to_string())?;
    save_config_to_db(&db, config)
}

pub fn persist_conversion_job(
    job_id: &str,
    file_path: &Path,
    total_pages: usize,
    markdown: Option<&str>,
    error_message: Option<&str>,
) {
    let Ok(db) = DbConnection::open_default() else {
        return;
    };

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string());

    let status = if error_message.is_some() {
        "failed"
    } else {
        "completed"
    };
    let stage = if error_message.is_some() {
        "Failed"
    } else {
        "Done"
    };

    let job_repo = JobRepository::new(db.get_conn());
    let _ = job_repo.upsert(&JobRecord {
        id: job_id.to_string(),
        file_path: file_path.to_string_lossy().to_string(),
        status: status.to_string(),
        progress_stage: stage.to_string(),
        current_page: total_pages,
        total_pages,
        created_at: now_secs.clone(),
        updated_at: now_secs.clone(),
        error_message: error_message.map(|s| s.to_string()),
    });

    if let Some(md) = markdown {
        let doc_repo = DocumentRepository::new(db.get_conn());
        let _ = doc_repo.insert(&DocumentRecord {
            id: format!("doc_{}", job_id),
            job_id: job_id.to_string(),
            file_path: file_path.to_string_lossy().to_string(),
            markdown_content: md.to_string(),
            version_id: 1,
            created_at: now_secs,
        });
    }
}

#[derive(Debug, Clone)]
pub struct HistorySummary {
    pub job_id: String,
    pub file_name: String,
    pub status: String,
    pub total_pages: usize,
}

pub fn load_recent_history(limit: usize) -> Vec<HistorySummary> {
    DbConnection::open_default()
        .ok()
        .and_then(|db| JobRepository::new(db.get_conn()).list_recent(limit).ok())
        .map(|rows| {
            rows.into_iter()
                .map(|r| {
                    let path = PathBuf::from(&r.file_path);
                    let file_name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| r.file_path.clone());
                    HistorySummary {
                        job_id: r.id,
                        file_name,
                        status: r.status,
                        total_pages: r.total_pages,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn load_history_document(
    job_id: &str,
) -> Result<(PathBuf, String, pdf_agent_core::schema::document::Document), String> {
    let db = DbConnection::open_default().map_err(|e| e.to_string())?;
    load_history_document_from_db(&db, job_id)
}

pub fn load_history_document_from_db(
    db: &DbConnection,
    job_id: &str,
) -> Result<(PathBuf, String, pdf_agent_core::schema::document::Document), String> {
    let doc_repo = DocumentRepository::new(db.get_conn());
    let rec = doc_repo
        .get_by_job(job_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("No saved document found for job '{}'", job_id))?;

    let path = PathBuf::from(&rec.file_path);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| rec.file_path.clone());
    let document = rebuild_document_from_markdown(&file_name, &rec.markdown_content);
    Ok((path, rec.markdown_content, document))
}

/// Reconstructs a lightweight editable `Document` AST from persisted Markdown so historical
/// conversions can be inspected, edited, and re-exported immediately.
pub fn rebuild_document_from_markdown(
    file_name: &str,
    markdown: &str,
) -> pdf_agent_core::schema::document::Document {
    use pdf_agent_core::schema::{document::Document, page::Page};

    let mut pages = Vec::new();
    let sections: Vec<&str> = markdown.split("<!-- Page ").collect();

    if sections.len() <= 1 {
        let blocks = parse_markdown_blocks(0, markdown);
        pages.push(Page::new(0, 612.0, 792.0, blocks));
    } else {
        for sec in sections.into_iter().skip(1) {
            let (page_num, body) = match sec.split_once("-->") {
                Some((num_str, rest)) => (
                    num_str.trim().parse::<usize>().unwrap_or(pages.len() + 1),
                    rest,
                ),
                None => (pages.len() + 1, sec),
            };
            let page_idx = page_num.saturating_sub(1);
            let blocks = parse_markdown_blocks(page_idx, body);
            pages.push(Page::new(page_idx, 612.0, 792.0, blocks));
        }
    }

    Document::new(file_name.to_string(), pages)
}

fn parse_markdown_blocks(
    page_idx: usize,
    section: &str,
) -> Vec<pdf_agent_core::schema::block::Block> {
    use pdf_agent_core::schema::{bbox::BBox, block::Block, block_type::BlockType};

    let mut blocks = Vec::new();
    let mut seq = 0usize;
    for chunk in section.split("\n\n") {
        let trimmed = chunk.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (btype, text) = if let Some(rest) = trimmed.strip_prefix("# ") {
            (BlockType::Heading1, rest.trim().to_string())
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            (BlockType::Heading2, rest.trim().to_string())
        } else if let Some(rest) = trimmed.strip_prefix("### ") {
            (BlockType::Heading3, rest.trim().to_string())
        } else if trimmed.starts_with('|') && trimmed.contains("---") {
            (BlockType::Table, trimmed.to_string())
        } else if trimmed.starts_with("$$") && trimmed.ends_with("$$") {
            let inner = trimmed
                .trim_start_matches("$$")
                .trim_end_matches("$$")
                .trim()
                .to_string();
            (BlockType::Equation, inner)
        } else if let Some(rest) = trimmed
            .strip_prefix("* ")
            .or_else(|| trimmed.strip_prefix("- "))
        {
            (BlockType::ListItem, rest.trim().to_string())
        } else {
            (BlockType::Text, trimmed.to_string())
        };
        let y0 = 40.0 + (seq as f64) * 36.0;
        blocks.push(Block::new(
            format!("p{}_b{}", page_idx, seq),
            BBox::new(40.0, y0, 560.0, y0 + 28.0),
            btype,
            text,
            vec![],
        ));
        seq += 1;
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_history_reload_roundtrip_in_memory_db() {
        let db = DbConnection::new_in_memory().expect("db");
        let job_repo = JobRepository::new(db.get_conn());
        job_repo
            .upsert(&JobRecord {
                id: "job_hist_1".to_string(),
                file_path: "sample.pdf".to_string(),
                status: "completed".to_string(),
                progress_stage: "Done".to_string(),
                current_page: 2,
                total_pages: 2,
                created_at: "100".to_string(),
                updated_at: "105".to_string(),
                error_message: None,
            })
            .expect("insert job");
        let doc_repo = DocumentRepository::new(db.get_conn());
        doc_repo
            .insert(&DocumentRecord {
                id: "doc_job_hist_1".to_string(),
                job_id: "job_hist_1".to_string(),
                file_path: "sample.pdf".to_string(),
                markdown_content: "<!-- Page 1 -->\n\n# Title\n\nBody text.\n\n<!-- Page 2 -->\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n".to_string(),
                version_id: 1,
                created_at: "105".to_string(),
            })
            .expect("insert doc");

        let (path, md, doc) = load_history_document_from_db(&db, "job_hist_1").expect("reload ok");
        assert_eq!(path, PathBuf::from("sample.pdf"));
        assert!(md.contains("# Title"));
        assert_eq!(doc.pages.len(), 2);
        assert_eq!(doc.pages[0].blocks[0].text, "Title");
        assert_eq!(
            doc.pages[1].blocks[0].block_type,
            pdf_agent_core::schema::block_type::BlockType::Table
        );
    }

    #[test]
    fn reports_missing_runtime_components() {
        let mut state = RuntimeReadiness {
            pdfium_ready: false, models_dir: PathBuf::new(),
            layout_ready: true, detection_ready: true, recognition_ready: true, dict_ready: false,
        };
        assert!(state.warning().unwrap().contains("PDFium"));
        state.pdfium_ready = true;
        assert!(state.warning().unwrap().contains("OCR"));
        state.dict_ready = true;
        assert_eq!(state.warning(), None);
    }

    #[test]
    fn test_settings_roundtrip_in_memory_db() {
        let db = DbConnection::new_in_memory().expect("in-memory db");
        let mut cfg = PipelineConfig {
            ocr_mode: "always".to_string(),
            output_format: "json".to_string(),
            page_range_spec: "1-3, 5".to_string(),
            ..Default::default()
        };
        cfg.llm.provider = "anthropic".to_string();
        cfg.llm.model_name = "claude-3-5-sonnet-latest".to_string();
        cfg.llm.base_url = "https://api.anthropic.com/v1".to_string();
        cfg.llm.daily_limit = 75_000;
        cfg.models.models_dir = Some("/sandbox/models".to_string());

        save_config_to_db(&db, &cfg).expect("save config");
        let loaded = load_config_from_db(&db);

        assert_eq!(loaded.ocr_mode, "always");
        assert_eq!(loaded.output_format, "json");
        assert_eq!(loaded.page_range_spec, "1-3, 5");
        assert_eq!(loaded.llm.provider, "anthropic");
        assert_eq!(loaded.llm.model_name, "claude-3-5-sonnet-latest");
        assert_eq!(loaded.llm.base_url, "https://api.anthropic.com/v1");
        assert_eq!(loaded.llm.daily_limit, 75_000);
        assert_eq!(loaded.models.models_dir.as_deref(), Some("/sandbox/models"));

        // Verify no secret API key column or setting is persisted in SQLite
        let all = db.get_all_settings().expect("all settings");
        assert!(all.iter().all(|s| !s.key.contains("api_key")));
    }
}
