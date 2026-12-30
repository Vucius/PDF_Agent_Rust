use iced::widget::scrollable;

#[derive(Debug, Clone)]
pub struct PreviewState {
    pub pdf_scroll_offset: f32,
    pub markdown_scroll_offset: f32,
    pub sync_enabled: bool,
    pub page_scope_only: bool,
    pub zoom_level: f32,
    pub show_logs: bool,
    pub is_patching: bool,
    pub is_direct_editing: bool,
    pub is_downloading_models: bool,
    pub model_download_status: Option<String>,
    pub is_batch_running: bool,
    pub batch_status: Option<String>,
    pub is_probing_ollama: bool,
    pub ollama_models: Vec<String>,
    pub ollama_status: Option<String>,
    pub tokens_used_today: i64,
    pub settings_status: Option<String>,
    pub recent_jobs_count: usize,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            pdf_scroll_offset: 0.0,
            markdown_scroll_offset: 0.0,
            sync_enabled: true,
            page_scope_only: true,
            zoom_level: 1.0,
            show_logs: false,
            is_patching: false,
            is_direct_editing: false,
            is_downloading_models: false,
            model_download_status: None,
            is_batch_running: false,
            batch_status: None,
            is_probing_ollama: false,
            ollama_models: Vec::new(),
            ollama_status: None,
            tokens_used_today: 0,
            settings_status: None,
            recent_jobs_count: 0,
        }
    }
}

pub fn pdf_scroll_id() -> scrollable::Id {
    scrollable::Id::new("pdf_preview_scroll")
}

pub fn markdown_scroll_id() -> scrollable::Id {
    scrollable::Id::new("markdown_preview_scroll")
}

/// Extracts the Markdown substring corresponding to `page_index` (0-indexed)
/// delimited by `<!-- Page N -->` markers produced by `MarkdownRenderer`.
pub fn extract_page_markdown_section(full_markdown: &str, page_index: usize) -> &str {
    let marker = format!("<!-- Page {} -->", page_index + 1);
    let Some(start_pos) = full_markdown.find(&marker) else {
        return full_markdown;
    };

    let after_marker = start_pos + marker.len();
    let tail = full_markdown.get(after_marker..).unwrap_or("");
    if let Some(rel_next) = tail.find("<!-- Page ") {
        full_markdown
            .get(start_pos..after_marker + rel_next)
            .unwrap_or(full_markdown)
            .trim()
    } else {
        full_markdown
            .get(start_pos..)
            .unwrap_or(full_markdown)
            .trim()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_page_markdown_section() {
        let md = "<!-- Page 1 -->\n\n# Intro\n\nHello\n\n<!-- Page 2 -->\n\n## Details\n\nWorld\n";
        let p1 = extract_page_markdown_section(md, 0);
        let p2 = extract_page_markdown_section(md, 1);
        assert!(p1.contains("# Intro") && !p1.contains("## Details"));
        assert!(p2.contains("## Details") && !p2.contains("# Intro"));
    }
}
