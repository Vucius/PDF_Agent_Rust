use crate::context::pipeline_context::PipelineContext;
use crate::error::Result;
use crate::processors::traits::DocumentProcessor;
use crate::schema::block_type::BlockType;
use crate::schema::document::Document;

/// Computes deterministic structural document metadata (detected title, page/block/table/
/// equation/image/review counts, and total character count) without spending external LLM tokens.
pub struct LlmSimpleMetaProcessor;

impl DocumentProcessor for LlmSimpleMetaProcessor {
    fn name(&self) -> &'static str {
        "LlmSimpleMetaProcessor"
    }

    fn process(&self, document: &mut Document, _ctx: &PipelineContext) -> Result<()> {
        let mut title: Option<String> = None;
        let mut block_count = 0usize;
        let mut heading_count = 0usize;
        let mut table_count = 0usize;
        let mut equation_count = 0usize;
        let mut image_count = 0usize;
        let mut review_count = 0usize;
        let mut char_count = 0usize;

        for page in &document.pages {
            for block in &page.blocks {
                if block.is_scan_source()
                    || (block.block_type == BlockType::Unknown && block.text.trim().is_empty())
                {
                    continue;
                }
                block_count += 1;
                char_count += block.text.chars().count();
                if block.needs_review {
                    review_count += 1;
                }
                if block.block_type.is_heading() {
                    heading_count += 1;
                    if title.is_none() && !block.text.trim().is_empty() {
                        title = Some(block.text.trim().to_string());
                    }
                }
                match block.block_type {
                    BlockType::Table => table_count += 1,
                    BlockType::Equation => equation_count += 1,
                    BlockType::Image => image_count += 1,
                    _ => {}
                }
            }
        }

        if let Some(t) = title {
            document.metadata.insert("title".to_string(), t);
        }
        document
            .metadata
            .insert("page_count".to_string(), document.pages.len().to_string());
        document
            .metadata
            .insert("block_count".to_string(), block_count.to_string());
        document
            .metadata
            .insert("heading_count".to_string(), heading_count.to_string());
        document
            .metadata
            .insert("table_count".to_string(), table_count.to_string());
        document
            .metadata
            .insert("equation_count".to_string(), equation_count.to_string());
        document
            .metadata
            .insert("image_count".to_string(), image_count.to_string());
        document
            .metadata
            .insert("needs_review_count".to_string(), review_count.to_string());
        document
            .metadata
            .insert("char_count".to_string(), char_count.to_string());
        document
            .metadata
            .insert("llm_meta_processed".to_string(), "true".to_string());

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::ServiceRegistry;
    use crate::schema::{bbox::BBox, block::Block, page::Page};

    #[test]
    fn test_meta_processor_populates_structural_stats() {
        let b1 = Block::new(
            "b1".into(),
            BBox::new(0.0, 0.0, 100.0, 20.0),
            BlockType::Heading1,
            "Quarterly Report".into(),
            vec![],
        );
        let b2 = Block::new(
            "b2".into(),
            BBox::new(0.0, 30.0, 100.0, 80.0),
            BlockType::Table,
            "| A | B |".into(),
            vec![],
        )
        .with_needs_review(true);
        let mut doc = Document::new(
            "q1.pdf".into(),
            vec![Page::new(0, 600.0, 800.0, vec![b1, b2])],
        );
        let ctx = PipelineContext::new(
            crate::config::PipelineConfig::default(),
            ServiceRegistry::new(),
        );

        LlmSimpleMetaProcessor.process(&mut doc, &ctx).expect("ok");

        assert_eq!(doc.metadata.get("title").map(String::as_str), Some("Quarterly Report"));
        assert_eq!(doc.metadata.get("table_count").map(String::as_str), Some("1"));
        assert_eq!(doc.metadata.get("needs_review_count").map(String::as_str), Some("1"));
        assert_eq!(doc.metadata.get("llm_meta_processed").map(String::as_str), Some("true"));
    }
}
