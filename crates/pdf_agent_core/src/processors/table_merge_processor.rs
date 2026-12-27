use crate::context::pipeline_context::PipelineContext;
use crate::error::Result;
use crate::processors::traits::DocumentProcessor;
use crate::schema::block_type::BlockType;
use crate::schema::document::Document;

pub struct TableMergeProcessor;

impl TableMergeProcessor {
    fn is_separator_line(line: &str) -> bool {
        let inner = line.trim().trim_matches('|');
        !inner.is_empty()
            && inner
                .chars()
                .all(|c| matches!(c, '-' | ':' | '|' | ' ' | '\t'))
            && inner.contains('-')
    }

    fn pipe_col_count(line: &str) -> Option<usize> {
        let t = line.trim();
        if !t.contains('|') {
            return None;
        }
        Some(t.trim_matches('|').split('|').count())
    }

    fn normalize_row_cells(line: &str) -> String {
        line.trim()
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join("|")
    }

    /// Strips a duplicated header + `| --- |` separator row from a continuation table on page `i+1`.
    fn strip_continuation_header(prev_table: &str, next_table: &str) -> String {
        let prev_first = prev_table
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        let next_lines: Vec<&str> = next_table
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();

        if next_lines.len() >= 2 && Self::is_separator_line(next_lines[1]) {
            let same_header = !prev_first.is_empty()
                && Self::normalize_row_cells(prev_first) == Self::normalize_row_cells(next_lines[0]);
            if same_header {
                return next_lines[2..].join("\n");
            }
        }

        // Also strip leading separator-only lines if the continuation had no repeated header
        let filtered: Vec<&str> = next_lines
            .into_iter()
            .skip_while(|l| Self::is_separator_line(l))
            .collect();
        filtered.join("\n")
    }
}

impl DocumentProcessor for TableMergeProcessor {
    fn name(&self) -> &'static str {
        "TableMergeProcessor"
    }

    fn process(&self, document: &mut Document, _ctx: &PipelineContext) -> Result<()> {
        let page_count = document.pages.len();
        if page_count < 2 {
            return Ok(());
        }

        for i in 0..page_count - 1 {
            let has_ending_table = document.pages[i]
                .blocks
                .last()
                .is_some_and(|b| b.block_type == BlockType::Table);
            let has_starting_table = document.pages[i + 1]
                .blocks
                .first()
                .is_some_and(|b| b.block_type == BlockType::Table);

            if !(has_ending_table && has_starting_table) {
                continue;
            }

            let prev_text_snapshot = document.pages[i]
                .blocks
                .last()
                .map(|b| b.text.clone())
                .unwrap_or_default();
            let next_text_raw = document.pages[i + 1].blocks[0].text.clone();

            // If both are GFM pipe tables, verify column counts are compatible
            let prev_cols = prev_text_snapshot
                .lines()
                .find_map(Self::pipe_col_count);
            let next_cols = next_text_raw.lines().find_map(Self::pipe_col_count);
            if let (Some(pc), Some(nc)) = (prev_cols, next_cols) {
                if pc != nc {
                    continue;
                }
            }

            let cleaned_next = Self::strip_continuation_header(&prev_text_snapshot, &next_text_raw);
            let mut next_lines = document.pages[i + 1].blocks[0].lines.clone();

            let last_idx_prev_page = document.pages[i].blocks.len() - 1;
            let prev_block = &mut document.pages[i].blocks[last_idx_prev_page];

            if !cleaned_next.trim().is_empty() {
                prev_block.text.push('\n');
                prev_block.text.push_str(&cleaned_next);
            }
            prev_block.lines.append(&mut next_lines);

            let next_block = &mut document.pages[i + 1].blocks[0];
            next_block.block_type = BlockType::Unknown;
            next_block.text.clear();
            next_block.lines.clear();
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::ServiceRegistry;
    use crate::schema::{bbox::BBox, block::Block, page::Page};

    fn make_block(id: &str, text: &str, btype: BlockType) -> Block {
        Block::new(
            id.to_string(),
            BBox::new(0.0, 0.0, 10.0, 10.0),
            btype,
            text.to_string(),
            vec![],
        )
    }

    #[test]
    fn test_table_merge_processor() {
        let b1 = make_block("1", "Text", BlockType::Text);
        let b2 = make_block("2", "Table Part 1", BlockType::Table);
        let page1 = Page::new(0, 800.0, 600.0, vec![b1, b2]);

        let b3 = make_block("3", "Table Part 2", BlockType::Table);
        let b4 = make_block("4", "More Text", BlockType::Text);
        let page2 = Page::new(1, 800.0, 600.0, vec![b3, b4]);

        let mut doc = Document::new("test.pdf".to_string(), vec![page1, page2]);
        let ctx = PipelineContext::new(
            crate::config::PipelineConfig::default(),
            ServiceRegistry::new(),
        );

        TableMergeProcessor.process(&mut doc, &ctx).unwrap();

        assert_eq!(doc.pages[0].blocks[1].text, "Table Part 1\nTable Part 2");
        assert_eq!(doc.pages[0].blocks[1].block_type, BlockType::Table);
        assert_eq!(doc.pages[1].blocks[0].text, "");
        assert_eq!(doc.pages[1].blocks[0].block_type, BlockType::Unknown);
    }

    #[test]
    fn test_table_merge_deduplicates_continuation_header() {
        let t1 = "| Name | Score |\n| --- | --- |\n| Alice | 95 |";
        let t2 = "| Name | Score |\n| --- | --- |\n| Bob | 98 |";
        let page1 = Page::new(0, 600.0, 800.0, vec![make_block("t1", t1, BlockType::Table)]);
        let page2 = Page::new(1, 600.0, 800.0, vec![make_block("t2", t2, BlockType::Table)]);

        let mut doc = Document::new("grades.pdf".to_string(), vec![page1, page2]);
        let ctx = PipelineContext::new(
            crate::config::PipelineConfig::default(),
            ServiceRegistry::new(),
        );

        TableMergeProcessor.process(&mut doc, &ctx).unwrap();

        assert_eq!(
            doc.pages[0].blocks[0].text,
            "| Name | Score |\n| --- | --- |\n| Alice | 95 |\n| Bob | 98 |"
        );
    }
}
