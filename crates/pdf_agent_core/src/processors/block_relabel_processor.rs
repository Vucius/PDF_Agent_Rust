use crate::context::pipeline_context::PipelineContext;
use crate::error::Result;
use crate::processors::traits::DocumentProcessor;
use crate::schema::block_type::BlockType;
use crate::schema::document::Document;
use std::collections::HashMap;

pub struct BlockRelabelProcessor;

impl BlockRelabelProcessor {
    fn normalize_margin_key(text: &str) -> String {
        text.trim()
            .chars()
            .map(|c| if c.is_ascii_digit() { '#' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase()
    }

    fn is_standalone_page_number(text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.len() > 24 {
            return false;
        }
        let stripped = trimmed
            .trim_matches(|c: char| matches!(c, '-' | '—' | '–' | '/' | '·' | '[' | ']' | '(' | ')' | ' '));
        if !stripped.is_empty() && stripped.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("page ") {
            let num_part = rest.split('/').next().unwrap_or("").trim();
            if !num_part.is_empty() && num_part.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
        if trimmed.starts_with('第') && trimmed.ends_with('页') {
            let mid = trimmed.trim_start_matches('第').trim_end_matches('页').trim();
            if !mid.is_empty() && mid.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
        false
    }
}

impl DocumentProcessor for BlockRelabelProcessor {
    fn name(&self) -> &'static str {
        "BlockRelabelProcessor"
    }

    fn process(&self, document: &mut Document, _ctx: &PipelineContext) -> Result<()> {
        let total_pages = document.pages.len();

        // 1. Detect repeating top/bottom margin headers & footers across multi-page documents
        let mut margin_freq: HashMap<String, usize> = HashMap::new();
        if total_pages >= 3 {
            for page in &document.pages {
                let top_band = page.height * 0.08;
                let bot_band = page.height * 0.92;
                let mut seen_on_page = std::collections::HashSet::new();
                for block in &page.blocks {
                    if block.block_type != BlockType::Text {
                        continue;
                    }
                    let txt = block.text.trim();
                    if txt.is_empty() || txt.chars().count() > 80 {
                        continue;
                    }
                    let in_margin = block.bbox.y1 <= top_band || block.bbox.y0 >= bot_band;
                    if in_margin {
                        let key = Self::normalize_margin_key(txt);
                        if seen_on_page.insert(key.clone()) {
                            *margin_freq.entry(key).or_insert(0) += 1;
                        }
                    }
                }
            }
        }

        let min_repeat = ((total_pages as f64) * 0.6).ceil().max(2.0) as usize;

        for page in &mut document.pages {
            let top_band = page.height * 0.08;
            let bot_band = page.height * 0.92;

            page.blocks.retain(|block| {
                if block.block_type != BlockType::Text {
                    return true;
                }
                let txt = block.text.trim();
                let in_margin = block.bbox.y1 <= top_band || block.bbox.y0 >= bot_band;
                if !in_margin {
                    return true;
                }
                if Self::is_standalone_page_number(txt) {
                    return false;
                }
                if total_pages >= 3 {
                    let key = Self::normalize_margin_key(txt);
                    if margin_freq.get(&key).copied().unwrap_or(0) >= min_repeat {
                        return false;
                    }
                }
                true
            });
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::ServiceRegistry;
    use crate::schema::{bbox::BBox, block::Block, page::Page};

    #[test]
    fn test_removes_repeating_headers_footers_and_page_numbers() {
        let mut pages = Vec::new();
        for i in 0..3 {
            let header = Block::new(
                format!("p{}_h", i),
                BBox::new(40.0, 15.0, 550.0, 35.0),
                BlockType::Text,
                "Annual Technical Report 2026".to_string(),
                vec![],
            );
            let body = Block::new(
                format!("p{}_b", i),
                BBox::new(40.0, 200.0, 550.0, 240.0),
                BlockType::Text,
                format!("Main content on page {}.", i + 1),
                vec![],
            );
            let footer = Block::new(
                format!("p{}_f", i),
                BBox::new(260.0, 760.0, 340.0, 780.0),
                BlockType::Text,
                format!("Page {}", i + 1),
                vec![],
            );
            pages.push(Page::new(i, 600.0, 800.0, vec![header, body, footer]));
        }

        let mut doc = Document::new("report.pdf".to_string(), pages);
        let ctx = PipelineContext::new(crate::config::PipelineConfig::default(), ServiceRegistry::new());
        BlockRelabelProcessor.process(&mut doc, &ctx).expect("ok");

        for (i, page) in doc.pages.iter().enumerate() {
            assert_eq!(page.blocks.len(), 1);
            assert_eq!(page.blocks[0].text, format!("Main content on page {}.", i + 1));
        }
    }
}
