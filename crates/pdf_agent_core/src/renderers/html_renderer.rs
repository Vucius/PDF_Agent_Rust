use crate::context::pipeline_context::PipelineContext;
use crate::error::Result;
use crate::renderers::traits::DocumentRenderer;
use crate::schema::block_type::BlockType;
use crate::schema::document::Document;

pub struct HtmlRenderer;

impl DocumentRenderer for HtmlRenderer {
    type Output = String;

    fn render(&self, document: &Document, _ctx: &PipelineContext) -> Result<Self::Output> {
        let mut html = String::new();
        html.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n");
        html.push_str("  <meta charset=\"UTF-8\" />\n");

        let title = html_escape(&document.file_name);
        html.push_str(&format!("  <title>{}</title>\n", title));
        html.push_str("  <style>\n");
        html.push_str("    body { font-family: -apple-system, BlinkMacSystemFont, \"Segoe UI\", sans-serif; line-height: 1.65; max-width: 860px; margin: 0 auto; padding: 24px; color: #1f2328; }\n");
        html.push_str("    table { border-collapse: collapse; width: 100%; margin: 1em 0; }\n");
        html.push_str("    th, td { border: 1px solid #d0d7de; padding: 8px 10px; text-align: left; }\n");
        html.push_str("    thead th { background-color: #f6f8fa; font-weight: 600; }\n");
        html.push_str("    figure { margin: 1.2em 0; text-align: center; }\n");
        html.push_str("    img { max-width: 100%; height: auto; border: 1px solid #e5e7eb; border-radius: 4px; }\n");
        html.push_str("    pre, code { background-color: #f6f8fa; padding: 2px 6px; border-radius: 4px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }\n");
        html.push_str("    pre { padding: 12px; overflow-x: auto; }\n");
        html.push_str("    .equation { margin: 1em 0; padding: 10px 14px; background: #f8fafc; border-left: 3px solid #64748b; font-family: ui-monospace, monospace; }\n");
        html.push_str("    .page-break { border-bottom: 1px dashed #cbd5e1; margin: 36px 0; text-align: center; color: #64748b; font-size: 0.85em; }\n");
        html.push_str("  </style>\n</head>\n<body>\n");

        for page in &document.pages {
            html.push_str(&format!("<div id=\"page-{}\" class=\"page\">\n", page.index + 1));
            let mut in_list = false;

            for block in &page.blocks {
                let trimmed = block.text.trim();
                if trimmed.is_empty() {
                    continue;
                }

                if block.block_type == BlockType::ListItem {
                    if !in_list {
                        html.push_str("  <ul>\n");
                        in_list = true;
                    }
                    html.push_str(&format!("    <li>{}</li>\n", html_escape(trimmed)));
                    continue;
                }

                if in_list {
                    html.push_str("  </ul>\n");
                    in_list = false;
                }

                match block.block_type {
                    BlockType::Heading1 => {
                        html.push_str(&format!("  <h1>{}</h1>\n", html_escape(trimmed)))
                    }
                    BlockType::Heading2 => {
                        html.push_str(&format!("  <h2>{}</h2>\n", html_escape(trimmed)))
                    }
                    BlockType::Heading3 => {
                        html.push_str(&format!("  <h3>{}</h3>\n", html_escape(trimmed)))
                    }
                    BlockType::Heading4 => {
                        html.push_str(&format!("  <h4>{}</h4>\n", html_escape(trimmed)))
                    }
                    BlockType::Heading5 => {
                        html.push_str(&format!("  <h5>{}</h5>\n", html_escape(trimmed)))
                    }
                    BlockType::Heading6 => {
                        html.push_str(&format!("  <h6>{}</h6>\n", html_escape(trimmed)))
                    }
                    BlockType::Table => render_html_table(&mut html, trimmed),
                    BlockType::Equation => html.push_str(&format!(
                        "  <div class=\"equation\">{}</div>\n",
                        html_escape(trimmed)
                    )),
                    BlockType::Code => html.push_str(&format!(
                        "  <pre><code>{}</code></pre>\n",
                        html_escape(trimmed)
                    )),
                    BlockType::Image => {
                        let escaped_src = html_escape(trimmed);
                        html.push_str(&format!(
                            "  <figure><img src=\"{}\" alt=\"Figure {}\" /></figure>\n",
                            escaped_src,
                            html_escape(&block.id)
                        ));
                    }
                    BlockType::Text | BlockType::Unknown => {
                        html.push_str(&format!("  <p>{}</p>\n", html_escape(trimmed)))
                    }
                    BlockType::ListItem => {}
                }
            }

            if in_list {
                html.push_str("  </ul>\n");
            }

            html.push_str("</div>\n");
            html.push_str(&format!(
                "<div class=\"page-break\">Page {}</div>\n",
                page.index + 1
            ));
        }

        html.push_str("</body>\n</html>");
        Ok(html)
    }
}

fn render_html_table(html: &mut String, raw: &str) {
    let lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return;
    }

    let is_pipe_table = lines.iter().all(|l| l.contains('|'));
    html.push_str("  <table>\n");
    if is_pipe_table {
        let mut header_emitted = false;
        let mut tbody_opened = false;
        for line in &lines {
            if is_markdown_table_separator(line) {
                continue;
            }
            let cells = parse_pipe_row(line);
            if !header_emitted {
                html.push_str("    <thead><tr>");
                for cell in cells {
                    html.push_str(&format!("<th>{}</th>", html_escape(cell)));
                }
                html.push_str("</tr></thead>\n");
                header_emitted = true;
            } else {
                if !tbody_opened {
                    html.push_str("    <tbody>\n");
                    tbody_opened = true;
                }
                html.push_str("      <tr>");
                for cell in cells {
                    html.push_str(&format!("<td>{}</td>", html_escape(cell)));
                }
                html.push_str("</tr>\n");
            }
        }
        if tbody_opened {
            html.push_str("    </tbody>\n");
        }
    } else {
        html.push_str("    <tbody>\n");
        for line in lines {
            html.push_str(&format!(
                "      <tr><td><pre>{}</pre></td></tr>\n",
                html_escape(line)
            ));
        }
        html.push_str("    </tbody>\n");
    }
    html.push_str("  </table>\n");
}

fn is_markdown_table_separator(line: &str) -> bool {
    let inner = line.trim().trim_matches('|');
    !inner.is_empty()
        && inner
            .chars()
            .all(|c| matches!(c, '-' | ':' | '|' | ' ' | '\t'))
        && inner.contains('-')
}

fn parse_pipe_row(line: &str) -> Vec<&str> {
    let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
    trimmed.split('|').map(str::trim).collect()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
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
    fn test_html_renderer() {
        let b1 = make_block("1", "Title", BlockType::Heading1);
        let b2 = make_block("2", "Some <text> & symbols", BlockType::Text);
        let b3 = make_block("3", "Item A", BlockType::ListItem);
        let b4 = make_block("4", "Item B", BlockType::ListItem);
        let b5 = make_block(
            "5",
            "| Col 1 | Col 2 |\n| --- | --- |\n| Val 1 | Val 2 |",
            BlockType::Table,
        );
        let b6 = make_block("6", "assets/p1_img1.png", BlockType::Image);
        let page1 = Page::new(0, 800.0, 600.0, vec![b1, b2, b3, b4, b5, b6]);

        let doc = Document::new("test.pdf".to_string(), vec![page1]);
        let ctx = PipelineContext::new(
            crate::config::PipelineConfig::default(),
            ServiceRegistry::new(),
        );

        let html = HtmlRenderer.render(&doc, &ctx).unwrap();

        assert!(html.contains("<h1>Title</h1>"));
        assert!(html.contains("<p>Some &lt;text&gt; &amp; symbols</p>"));
        assert!(html.contains("<ul>\n    <li>Item A</li>\n    <li>Item B</li>\n  </ul>"));
        assert!(html.contains("<thead><tr><th>Col 1</th><th>Col 2</th></tr></thead>"));
        assert!(html.contains("<tr><td>Val 1</td><td>Val 2</td></tr>"));
        assert!(html.contains("<img src=\"assets/p1_img1.png\""));
        assert!(html.contains("<!DOCTYPE html>"));
    }
}
