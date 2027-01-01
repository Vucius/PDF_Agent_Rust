use crate::context::pipeline_context::PipelineContext;
use crate::error::Result;
use crate::processors::traits::DocumentProcessor;
use crate::schema::block_type::BlockType;
use crate::schema::document::Document;
use crate::schema::line::Line;

#[path = "derivation.rs"]
mod derivation;

pub struct EquationProcessor;

impl EquationProcessor {
    // PDFium sometimes exposes an accent immediately after its base glyph.
    fn atom(text: &str) -> String {
        for accent in [r"\widehat", r"\hat", r"\bar", r"\tilde"] {
            if let Some(prefix) = text.strip_suffix(accent) {
                if let Some(last) = prefix.chars().next_back().filter(char::is_ascii_alphabetic) {
                    let head = prefix.strip_suffix(last).unwrap_or(prefix);
                    // An adjacent coefficient (Ax) is fine, a LaTeX command (\max) is not.
                    if !head
                        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                        .ends_with('\\')
                    {
                        return format!("{head}{accent}{{{last}}}");
                    }
                }
            }
        }
        match text {
            "∑" => r"\sum",
            "∫" => r"\int",
            "∏" => r"\prod",
            "∞" => r"\infty",
            _ => text,
        }
        .to_string()
    }

    fn script_token(text: &str) -> Option<String> {
        let compact = text.replace(' ', "").replace('−', "-");
        if matches!(compact.as_str(), r"\infty" | "∞" | r"\ast" | r"\top") {
            return Some(Self::atom(&compact));
        }
        if compact.chars().any(char::is_alphanumeric)
            && compact
                .chars()
                .all(|c| c.is_alphanumeric() || "+-=".contains(c))
            && !compact.ends_with(['=', '+', '-'])
        {
            return Some(compact);
        }
        None
    }

    // PDFium sometimes groups two small glyphs at the same x position
    // into a single span even though one is above and one below the base.
    fn paired_scripts(
        base: &crate::schema::span::Span,
        span: &crate::schema::span::Span,
    ) -> Option<String> {
        let [a, b] = span.chars.as_slice() else {
            return None;
        };
        let (top, bot) = if a.bbox.y0 < b.bbox.y0 {
            (a, b)
        } else {
            (b, a)
        };
        let mid = (base.bbox.y0 + base.bbox.y1) * 0.5;
        let h = base.bbox.height();
        if h <= 0.
            || span.font_size >= base.font_size * 0.85
            || (span.bbox.x0 - base.bbox.x1).abs() > 0.4 * h
            || top.bbox.x0.max(bot.bbox.x0) >= top.bbox.x1.min(bot.bbox.x1)
            || top.bbox.y1 > mid + 0.15 * h
            || bot.bbox.y0 < mid - 0.15 * h
            || a.value.to_owned() + &b.value != span.text
        {
            return None;
        }
        Some(format!(
            "^{{{}}}_{{{}}}",
            Self::script_token(&top.value)?,
            Self::script_token(&bot.value)?
        ))
    }

    fn math_run(line: &Line) -> String {
        Self::render_spans(line.spans.iter())
    }

    fn render_spans<'a>(spans: impl Iterator<Item = &'a crate::schema::span::Span>) -> String {
        let mut out = String::new();
        let mut base: Option<&crate::schema::span::Span> = None;
        let mut scripts = [false; 2];
        for span in spans {
            let token = span.text.trim();
            if token.is_empty() {
                continue;
            }
            if let Some(prev) = base {
                if scripts == [false; 2] {
                    if let Some(pair) = Self::paired_scripts(prev, span) {
                        out.push_str(&pair);
                        scripts = [true; 2];
                        continue;
                    }
                }
                let h = prev.bbox.height();
                let gap = span.bbox.x0 - prev.bbox.x1;
                let shift = (span.bbox.y0 + span.bbox.y1 - prev.bbox.y0 - prev.bbox.y1) * 0.5;
                let raised = shift < 0.;
                // Accents increase the measured box height without changing the baseline.
                let displaced =
                    shift.abs() > h * 0.15 || (!raised && span.bbox.y0 - prev.bbox.y0 > h * 0.25);
                if h > 0.
                    && gap.abs() < h * 0.4
                    && span.bbox.height() < h * 0.85
                    && displaced
                    && !scripts[raised as usize]
                    && !prev.text.trim_end().ends_with(['=', '+', '-', ','])
                {
                    if let Some(script) = Self::script_token(token) {
                        out.push(if raised { '^' } else { '_' });
                        out.push_str(&format!("{{{script}}}"));
                        scripts[raised as usize] = true;
                        continue;
                    }
                }
                out.push(' ');
            }
            out.push_str(&Self::atom(token));
            base = Some(span);
            scripts = [false; 2];
        }
        out
    }

    // A left equation number can group with the trailing condition, leaving
    // the expression in a separate PDF line on the same physical baseline.
    fn shared_baseline(lines: &[Line]) -> Option<String> {
        let [a, b] = lines else { return None };
        let h = a.bbox.height().min(b.bbox.height());
        if h <= 0. || (a.bbox.y0 + a.bbox.y1 - b.bbox.y0 - b.bbox.y1).abs() > 0.5 * h {
            return None;
        }
        let mut spans: Vec<_> = a.spans.iter().chain(&b.spans).collect();
        spans.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
        if spans
            .windows(2)
            .any(|w| w[0].bbox.x1 - w[1].bbox.x0 > 0.25 * h)
        {
            return None;
        }
        Some(Self::render_spans(spans.into_iter()))
    }

    // Only reconstruct when both short runs occupy the same gap in the main
    // baseline. An arbitrary three-line equation need not contain a fraction.
    fn stacked_fraction(lines: &[Line]) -> Option<String> {
        let (top, bottom, prefix, suffix, gap_start, gap_end, baseline, radical) = match lines {
            [top, middle, bottom] => {
                let [left, right] = middle.spans.as_slice() else {
                    return None;
                };
                let raw = left.text.trim_end();
                let radical = raw.ends_with('√');
                if !radical && !raw.ends_with('=') {
                    return None;
                }
                (
                    top,
                    bottom,
                    raw.trim_end_matches('√').to_string(),
                    right.text.clone(),
                    left.bbox.x1,
                    right.bbox.x0,
                    right.bbox,
                    radical,
                )
            }
            // PDFium can split the punctuation after a fraction into a separate line.
            [top, lhs, rhs, bottom]
                if lhs.text().trim_end().ends_with('=')
                    && matches!(rhs.text().trim(), "." | "," | ";" | ")")
                    && (lhs.bbox.y0 - rhs.bbox.y0).abs() < rhs.bbox.height() * 0.5 =>
            {
                (
                    top,
                    bottom,
                    Self::math_run(lhs),
                    rhs.text(),
                    lhs.bbox.x1,
                    rhs.bbox.x0,
                    rhs.bbox,
                    false,
                )
            }
            _ => return None,
        };
        let center = |line: &Line| (line.bbox.x0 + line.bbox.x1) / 2.0;
        let h = baseline.height();
        let start = if radical {
            gap_start - 1.5 * h
        } else {
            gap_start - 0.25 * h
        };
        if h <= 0.0
            || !prefix.contains('=')
            || prefix.contains('√')
            || gap_end <= gap_start
            || top.bbox.y1 >= baseline.y1
            || bottom.bbox.y1 <= baseline.y1
            || top.bbox.y0 >= baseline.y0
            || bottom.bbox.y0 <= baseline.y0
            || bottom.bbox.y0 - top.bbox.y1 > h
            || (center(top) - center(bottom)).abs() > h
            || [top, bottom].iter().any(|line| {
                line.bbox.x0 < start
                    || line.bbox.x1 > gap_end + h * 0.25
                    || line.spans.is_empty()
                    || line.text().contains(['=', '√'])
            })
        {
            return None;
        }
        let num = Self::math_run(top);
        let den = Self::math_run(bottom);
        if num.is_empty() || den.is_empty() {
            return None;
        }
        let den = if radical {
            format!(r"\sqrt{{{den}}}")
        } else {
            den
        };
        Some(format!(r"{prefix}\frac{{{num}}}{{{den}}}{suffix}"))
    }

    fn strip_math_delimiters(raw: &str) -> (String, bool) {
        let trimmed = raw.trim();
        if let Some(inner) = trimmed
            .strip_prefix("$$")
            .and_then(|s| s.strip_suffix("$$"))
        {
            return (inner.trim().to_string(), true);
        }
        if let Some(inner) = trimmed
            .strip_prefix("\\[")
            .and_then(|s| s.strip_suffix("\\]"))
        {
            return (inner.trim().to_string(), true);
        }
        if let Some(inner) = trimmed
            .strip_prefix("<math>")
            .and_then(|s| s.strip_suffix("</math>"))
        {
            return (inner.trim().to_string(), true);
        }
        (trimmed.to_string(), false)
    }

    /// Marker-style `unwrap_math` check: verifies whether the cleaned equation contains
    /// genuine LaTeX or mathematical operators; plain prose mislabeled as Formula is unwrapped.
    fn contains_math_signal(text: &str) -> bool {
        text.chars().any(|c| {
            matches!(
                c,
                '^' | '_' | '\\' | '{' | '}' | '=' | '∏' | '∑' | '∫' | '√' | '≤' | '≥' | '≠' | '±'
                    | '×' | '÷' | '∞' | '≈' | '∈' | '∀' | '∃' | '∂' | '∇' | 'α'..='ω'
                    | 'Α'..='Ω'
            )
        })
    }

    fn clean_plain_latex_escapes(text: &str) -> String {
        text.replace("\\%", "%")
            .replace("\\$", "$")
            .replace("\\_", "_")
            .replace("\\\\", " ")
            .trim()
            .to_string()
    }
}

impl DocumentProcessor for EquationProcessor {
    fn name(&self) -> &'static str {
        "EquationProcessor"
    }

    fn process(&self, document: &mut Document, _ctx: &PipelineContext) -> Result<()> {
        for page in &mut document.pages {
            for block in &mut page.blocks {
                let (inner, had_fences) = Self::strip_math_delimiters(&block.text);
                if inner.is_empty() {
                    continue;
                }

                if had_fences {
                    if Self::contains_math_signal(&inner) {
                        block.block_type = BlockType::Equation;
                        block.text = inner;
                    } else {
                        block.block_type = BlockType::Text;
                        block.text = Self::clean_plain_latex_escapes(&inner);
                    }
                } else if block.block_type == BlockType::Equation {
                    if Self::contains_math_signal(&inner) {
                        block.text = match block.lines.as_slice() {
                            [line]
                                if line.text().trim() == inner
                                    && !inner.contains(['^', '_', '{', '}']) =>
                            {
                                Self::math_run(line)
                            }
                            lines if lines.len() > 1 => {
                                block.needs_review = true;
                                if inner.contains(['^', '_', '{', '}']) {
                                    inner
                                } else {
                                    Self::stacked_fraction(lines)
                                        .or_else(|| Self::shared_baseline(lines))
                                        .or_else(|| derivation::reconstruct(lines))
                                        .unwrap_or(inner)
                                }
                            }
                            _ => inner,
                        };
                    } else {
                        // Unwrap false-positive layout/OCR formula blocks into plain text
                        block.block_type = BlockType::Text;
                        block.text = Self::clean_plain_latex_escapes(&inner);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::pipeline_context::PipelineContext;
    use crate::schema::{bbox::BBox, block::Block, page::Page};

    fn make_block(id: &str, text: &str) -> Block {
        Block::new(
            id.to_string(),
            BBox::new(0.0, 0.0, 10.0, 10.0),
            BlockType::Text,
            text.to_string(),
            vec![],
        )
    }

    #[test]
    fn test_equation_processor() {
        let b1 = make_block("1", "$$ x^2 + y^2 = r^2 $$");
        let b2 = make_block("2", "\\[ E = mc^2 \\]");
        let b3 = make_block("3", "This is normal text $$ inline $$ test.");
        let b4 = Block::new(
            "4".to_string(),
            BBox::new(0.0, 0.0, 10.0, 10.0),
            BlockType::Equation,
            "<math>Just a plain sentence</math>".to_string(),
            vec![],
        );

        let page = Page::new(0, 800.0, 600.0, vec![b1, b2, b3, b4]);
        let mut doc = Document::new("test.pdf".to_string(), vec![page]);
        let ctx = PipelineContext::new(
            crate::config::PipelineConfig::default(),
            crate::context::ServiceRegistry::new(),
        );

        let processor = EquationProcessor;
        processor.process(&mut doc, &ctx).expect("eq ok");

        assert_eq!(doc.pages[0].blocks[0].block_type, BlockType::Equation);
        assert_eq!(doc.pages[0].blocks[0].text, "x^2 + y^2 = r^2");
        assert_eq!(doc.pages[0].blocks[1].block_type, BlockType::Equation);
        assert_eq!(doc.pages[0].blocks[1].text, "E = mc^2");
        assert_eq!(doc.pages[0].blocks[2].block_type, BlockType::Text);
        // Plain text inside <math> should be unwrapped back to Text
        assert_eq!(doc.pages[0].blocks[3].block_type, BlockType::Text);
        assert_eq!(doc.pages[0].blocks[3].text, "Just a plain sentence");
    }
}
