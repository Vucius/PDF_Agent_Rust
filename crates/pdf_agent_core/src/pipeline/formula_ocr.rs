use crate::context::pipeline_context::PipelineContext;
use crate::error::{Error, Result};
use crate::pipeline::cancel_token::CancelToken;
use crate::providers::traits::{DocumentProvider, OcrService};
use crate::schema::{block::Block, block_type::BlockType, document::Document};

fn formula_crop(block: &Block) -> bool {
    block.block_type == BlockType::Image && block.text.contains("_formula")
}

/// Run after reading order and label attachment. Keep each source crop adjacent
/// to its prediction, even at high token confidence.
pub(super) fn recognize_scans(
    document: &mut Document,
    provider: &dyn DocumentProvider,
    ctx: &PipelineContext,
    cancel: &CancelToken,
) -> Result<()> {
    let Some(ocr) = ctx.registry.get::<OcrService>() else {
        return Ok(());
    };
    let mut pages = document
        .pages
        .iter_mut()
        .filter(|page| {
            page.blocks.iter().any(Block::is_scan_source) && page.blocks.iter().any(formula_crop)
        })
        .peekable();
    if pages.peek().is_none() {
        return Ok(());
    }
    let mut model = match ocr.formula_recognizer() {
        Ok(Some(model)) => model,
        Ok(None) => return Ok(()),
        Err(err) => {
            eprintln!("Formula OCR unavailable, keeping original crops: {err}");
            return Ok(());
        }
    };
    for page in pages {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let image =
            match provider.render_page(page.index, ctx.config.models.dpi_ocr.clamp(192, 300)) {
                Ok(image) => image,
                Err(err) => {
                    eprintln!(
                        "Cannot render formula crops on page {}: {err}",
                        page.index + 1
                    );
                    continue;
                }
            };
        let mut blocks = Vec::with_capacity(page.blocks.len());
        for mut block in std::mem::take(&mut page.blocks) {
            let crop = formula_crop(&block)
                .then(|| image.crop_rgba(page.width, page.height, block.bbox, 3.0))
                .flatten();
            let Some((crop, _)) = crop else {
                blocks.push(block);
                continue;
            };
            match model.recognize(&crop, cancel) {
                Ok(Some((latex, score))) => {
                    let latex = reconcile_digits(&latex, &block);
                    let id = format!("{}_latex", block.id);
                    block.id.push_str("_formula_source");
                    block.needs_review = false;
                    blocks.push(
                        Block::new(id, block.bbox, BlockType::Equation, latex, vec![])
                            .with_confidence(score)
                            .with_needs_review(true),
                    );
                }
                Ok(None) => (),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(err) => eprintln!("Formula OCR failed for {}: {err}", block.id),
            }
            blocks.push(block);
        }
        page.blocks = blocks;
    }
    Ok(())
}

// Italic ones can look like capital I to the formula decoder. Only resolve
// isolated additive terms backed by the same local context in independent OCR.
fn reconcile_digits(latex: &str, block: &Block) -> String {
    if !latex.contains('I') || latex.contains("\\text") {
        return latex.to_owned();
    }
    let lines: Vec<_> = block
        .lines
        .iter()
        .map(|line| line.text().split_whitespace().collect::<String>())
        .collect();
    if lines.iter().any(|s| s.contains('I')) {
        return latex.to_owned();
    }
    let mut result = latex.to_owned();
    let mut evidence = std::collections::HashSet::new();
    let mut chars = latex
        .char_indices()
        .filter(|(_, c)| !c.is_whitespace() && *c != '~')
        .peekable();
    let (mut prev, mut op) = (' ', ' ');
    while let Some((index, ch)) = chars.next() {
        let next = if ch == 'I'
            && latex
                .get(index + 1..)
                .is_some_and(|s| s.starts_with("\\right)"))
        {
            Some(')')
        } else {
            chars.peek().map(|(_, c)| *c)
        };
        if ch == 'I'
            && matches!(op, '+' | '-')
            && prev.is_ascii_alphanumeric()
            && matches!(next, None | Some('}' | ')' | '.' | ','))
        {
            let end = next.filter(|&c| c != '}');
            let anchor = format!("{prev}{op}1");
            let hits = lines
                .iter()
                .filter(|s| {
                    if let Some(c) = end {
                        s.contains(&format!("{anchor}{c}"))
                    } else {
                        s.ends_with(&anchor)
                    }
                })
                .count();
            if hits == 1 && evidence.insert((anchor, end)) {
                result.replace_range(index..index + 1, "1");
            }
        }
        if ch != '}' {
            prev = op;
            op = ch;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{bbox::BBox, line::Line, span::Span};

    fn crop(raw: &str) -> Block {
        let bbox = BBox::new(0., 0., 200., 60.);
        let span = Span::new(raw.to_owned(), "OCR".into(), 14., bbox, vec![]);
        Block::new(
            "b".into(),
            bbox,
            BlockType::Image,
            "assets/p1_formula1.png".into(),
            vec![Line::new(vec![span], bbox)],
        )
    }

    #[test]
    fn italic_digit_requires_independent_context() {
        let latex = r"\left(t+I\right)^{3}=t^{3}+I";
        assert_eq!(
            reconcile_digits(latex, &crop("(t+1) = t3+1")),
            r"\left(t+1\right)^{3}=t^{3}+1"
        );
        for raw in ["", "(t+I) = t3+I", "s+1", "t+10", "t+I = t3+1"] {
            assert_eq!(reconcile_digits(latex, &crop(raw)), latex);
        }
        for formula in ["A+I", "I+I", "t+I_k", "t+Ix", r"\text{t+I}"] {
            assert_eq!(reconcile_digits(formula, &crop("t+1")), formula);
        }
    }
}
