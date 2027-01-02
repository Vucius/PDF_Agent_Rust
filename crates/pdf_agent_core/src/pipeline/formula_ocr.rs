use crate::context::pipeline_context::PipelineContext;
use crate::error::{Error, Result};
use crate::pipeline::cancel_token::CancelToken;
use crate::providers::traits::{DocumentProvider, OcrService};
use crate::schema::{block::Block, block_type::BlockType, document::Document};

use crate::providers::traits::{FormulaRecognizer, FormulaRegion, PageImage};
use crate::schema::{bbox::BBox, page::Page};

fn covered(r: BBox, by: BBox) -> bool {
    let w = (r.x1.min(by.x1) - r.x0.max(by.x0)).max(0.);
    let h = (r.y1.min(by.y1) - r.y0.max(by.y0)).max(0.);
    r.width() > 0. && r.height() > 0. && w * h >= 0.72 * r.width() * r.height()
}

fn source(page: usize, seq: usize, region: FormulaRegion) -> Block {
    Block::new(
        format!("p{page}_mfd{seq}"),
        region.bbox,
        BlockType::Image,
        format!("assets/p{}_formula_mfd{seq}.png", page + 1),
        vec![],
    )
    .with_confidence(region.confidence)
    .with_needs_review(true)
}

// Independently detect math on the whole scan. A large aligned derivation may
// contain several smaller detections; in that case preserve the original crop.
fn supplement(
    page: &mut Page,
    image: &PageImage,
    model: &mut dyn FormulaRecognizer,
    cancel: &CancelToken,
) -> Result<()> {
    let mut regions = match model.detect(image, page.width, page.height) {
        Ok(regions) => regions,
        Err(e) => {
            eprintln!("Formula detection unavailable: {e}");
            return Ok(());
        }
    };
    for b in page.blocks.iter().filter(|b| formula_crop(b)) {
        if inline_host(page, b.bbox).is_some()
            && !regions
                .iter()
                .any(|hit| hit.bbox.coverage_of_smaller(&b.bbox) > 0.55 && hit.confidence >= 0.6)
        {
            regions.push(FormulaRegion {
                bbox: b.bbox,
                inline: true,
                confidence: b.confidence,
            });
        }
    }
    for (seq, region) in regions.into_iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let r = region.bbox;
        if region.confidence < 0.60
            || page.blocks.iter().any(|b| {
                matches!(b.block_type, BlockType::Table | BlockType::Code) && r.overlaps(&b.bbox)
            })
        {
            continue;
        }
        let existing = page
            .blocks
            .iter()
            .position(|b| formula_crop(b) && r.coverage_of_smaller(&b.bbox) > 0.55);
        if region.inline {
            if insert_inline(
                page,
                image,
                model,
                cancel,
                source(page.index, seq, region),
                existing,
            )? {
                continue;
            }
            if r.width() < r.height() * 1.4 {
                continue;
            }
        }
        if existing.is_some() {
            continue;
        }
        let pos = page
            .blocks
            .iter()
            .position(|b| b.is_scan_source() || b.bbox.y0 > r.y0 || covered(b.bbox, r))
            .unwrap_or(page.blocks.len());
        page.blocks.insert(pos, source(page.index, seq, region));
    }
    Ok(())
}

fn insert_inline(
    page: &mut Page,
    image: &PageImage,
    model: &mut dyn FormulaRecognizer,
    cancel: &CancelToken,
    mut link: Block,
    existing: Option<usize>,
) -> Result<bool> {
    let r = link.bbox;
    // Never remove a larger display equation for a nested inline prediction.
    if existing.is_some_and(|idx| !covered(page.blocks[idx].bbox, r)) {
        return Ok(false);
    }

    let Some(host) = inline_host(page, r) else {
        return Ok(false);
    };
    let Some((pixels, _)) = image.crop_rgba(page.width, page.height, r, 2.) else {
        return Ok(false);
    };
    let Some((latex, score)) = predict(model, &pixels, cancel)? else {
        return Ok(false);
    };
    let Some(text) = splice(page, image, model, host, r, &latex) else {
        return Ok(false);
    };
    let b = &mut page.blocks[host];
    b.text = text;
    b.needs_review = true;
    b.confidence = b.confidence.min(score);
    link.id.push_str("_formula_source");
    link.needs_review = true;
    let mut pos = host + 1;
    while let Some(other) = page.blocks.get(pos) {
        if !other.id.ends_with("_formula_source") || other.bbox.x0 > r.x0 {
            break;
        }
        pos += 1;
    }
    page.blocks.insert(pos, link);
    if let Some(old) = existing {
        page.blocks.remove(if old >= pos { old + 1 } else { old });
    }
    Ok(true)
}

pub(super) fn predict(
    model: &mut dyn FormulaRecognizer,
    image: &PageImage,
    cancel: &CancelToken,
) -> Result<Option<(String, f32)>> {
    match model.recognize(image, cancel) {
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(err) => {
            eprintln!("Formula OCR failed: {err}");
            Ok(None)
        }
        result => result,
    }
}

fn inline_host(page: &Page, r: BBox) -> Option<usize> {
    page.blocks.iter().position(|b| {
        b.block_type == BlockType::Text
            && b.lines
                .iter()
                .any(|l| covered(r, l.bbox) && l.bbox.width() > r.width() + r.height())
    })
}

// CTC has no reliable per-character coordinates. Read the two text fragments
// independently, then replace only the interval supported by both anchors.
fn splice(
    page: &Page,
    image: &PageImage,
    model: &dyn FormulaRecognizer,
    host: usize,
    r: BBox,
    latex: &str,
) -> Option<String> {
    let b = &page.blocks[host];
    let target = b.lines.iter().find(|l| covered(r, l.bbox))?;
    let original = target.text();
    let line = target.bbox;
    let read = |x0, x1| {
        if x1 - x0 < line.height() * 0.35 {
            return Some(String::new());
        }
        let (crop, _) = image.crop_rgba(
            page.width,
            page.height,
            BBox::new(x0, line.y0, x1, line.y1),
            0.,
        )?;
        model.read_fragment(&crop)
    };
    let prefix = read(line.x0, r.x0)?;
    let suffix = read(r.x1, line.x1)?;
    let (left, middle, right) = anchored(&original, &prefix, &suffix)?;
    if b.text.matches(&original).count() == 1 {
        let replacement = format!("{left} ${latex}$ {right}");
        return Some(b.text.replacen(&original, replacement.trim(), 1));
    }
    // Another inline expression may already have changed this line.
    if !b.text.contains('$') || b.text.matches(middle).count() != 1 {
        return None;
    }
    let (before, after) = b.text.split_once(middle)?;
    if before.matches('$').count() % 2 != 0
        || (!after.trim().starts_with(right) && !before.trim().ends_with(left))
    {
        return None;
    }
    Some(format!("{before}${latex}${after}"))
}

// Compare without CTC spacing but take the replacement boundaries from the
// original UTF-8 line so that surrounding words and punctuation survive.
fn anchored<'a>(
    original: &'a str,
    prefix: &str,
    suffix: &str,
) -> Option<(&'a str, &'a str, &'a str)> {
    let original = original.trim();
    let mut text = original;
    for c in prefix.chars().filter(|c| !c.is_whitespace()) {
        text = text.trim_start().strip_prefix(c)?;
    }
    let left = original.get(..original.len() - text.len())?.trim();
    let tail = text;
    for c in suffix.chars().rev().filter(|c| !c.is_whitespace()) {
        text = text.trim_end().strip_suffix(c)?;
    }
    let right = tail.get(text.len()..)?.trim();
    let middle = text.trim();
    if middle.is_empty()
        || middle.contains('$')
        || middle
            .split_whitespace()
            .any(|s| s.chars().all(char::is_alphabetic) && s.chars().count() > 5)
    {
        return None;
    }
    Some((left, middle, right))
}

// Short centered radicals sometimes become digits in CTC. Strong mathematical
// glyphs can also survive when layout labels a faint formula as a heading.
fn suspect(b: &Block, width: f64, math_page: bool) -> bool {
    if !(b.block_type == BlockType::Text || b.block_type.is_heading())
        || b.lines.len() != 1
        || b.text.chars().count() > 32
        || b.text.contains('$')
        || b.confidence >= 0.75
    {
        return false;
    }
    b.text.contains(['∫', '∑', '√', '∏'])
        || (math_page
            && b.text.chars().count() <= 12
            && b.text.contains(|c: char| c.is_ascii_digit())
            && (b.bbox.x0 + b.bbox.x1 - width).abs() < 0.25 * width)
}

// CTC may split a handwritten fraction into multiple garbled text spans.
// Only probe isolated fragments in a column dominated by display equations.
fn compact_candidate(b: &Block, known: &[BBox], width: f64) -> bool {
    if known.len() < 3
        || b.block_type != BlockType::Text
        || b.lines.len() > 3
        || b.text.chars().count() > 12
        || b.bbox.height() < 20.
        || b.bbox.width() > width * 0.25
    {
        return false;
    }
    let mid = (b.bbox.x0 + b.bbox.x1) / 2.;
    if known.iter().filter(|r| r.x0 <= mid && mid <= r.x1).count() < 3 {
        return false;
    }
    let symbols = b.text.contains(['+', '-', '=', '∑', '√', '/', '\\']);
    let letters = (1..=3).contains(&b.text.len()) && b.text.chars().all(|c| c.is_ascii_uppercase());
    (symbols && b.confidence < 0.75) || letters
}

fn verified_fragment(b: &Block, latex: &str, score: f32) -> bool {
    if score < 0.85 {
        return false;
    }
    let same = latex
        .chars()
        .filter(|c| !c.is_whitespace())
        .eq(b.text.chars());
    (same && b.text.chars().all(|c| c.is_ascii_uppercase()))
        || (latex.contains("\\frac") && latex.contains("\\sqrt"))
}

fn strong_math(s: &str, score: f32) -> bool {
    score >= 0.90
        && ["\\sqrt", "\\frac", "\\sum", "\\int", "\\prod"]
            .iter()
            .any(|op| s.contains(op))
}

pub(super) fn formula_crop(block: &Block) -> bool {
    block.block_type == BlockType::Image
        && !block.id.ends_with("_formula_source")
        && block.text.contains("_formula")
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
        .filter(|page| page.blocks.iter().any(Block::is_scan_source))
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
        super::scan_rows::detach_prose(&mut page.blocks);
        supplement(page, &image, model.as_mut(), cancel)?;
        let known: Vec<_> = page
            .blocks
            .iter()
            .filter(|b| formula_crop(b))
            .map(|b| b.bbox)
            .collect();
        let mut budget = 4;
        let mut blocks = Vec::with_capacity(page.blocks.len());
        let mut recovered = Vec::new();
        let mut pending = std::mem::take(&mut page.blocks)
            .into_iter()
            .enumerate()
            .peekable();
        while let Some((idx, mut block)) = pending.next() {
            let compact = compact_candidate(&block, &known, page.width);
            let rescue = budget > 0
                && (compact || suspect(&block, page.width, !known.is_empty()))
                && !known.iter().any(|b| covered(block.bbox, *b));
            if !formula_crop(&block) && !rescue {
                blocks.push(block);
                continue;
            }
            let pad = if rescue {
                budget -= 1;
                2.
            } else {
                3.
            };
            let Some((crop, _)) = image.crop_rgba(page.width, page.height, block.bbox, pad) else {
                blocks.push(block);
                continue;
            };
            let scale = image.height as f64 / page.height;
            let mut result = None;
            if !rescue {
                let next = pending.peek().map(|(_, b)| b);
                if let Some((joint, union)) =
                    super::scan_rows::joint_crop(&block, next, &image, page.width, page.height)
                {
                    result = super::scan_rows::aligned(&joint, scale, model.as_mut(), cancel)?;
                    if result.is_some() {
                        if let Some((_, extra)) = pending.next() {
                            block.lines.extend(extra.lines);
                            block.bbox = union;
                        }
                    }
                }
            }
            if result.is_none() {
                result = predict(model.as_mut(), &crop, cancel)?;
                let complete = result
                    .as_ref()
                    .is_some_and(|(s, _)| s.contains("\\begin{aligned}"));
                if !rescue && !complete {
                    result =
                        super::scan_rows::aligned(&crop, scale, model.as_mut(), cancel)?.or(result);
                }
            }
            if let Some((latex, score)) = result.filter(|(s, p)| {
                !rescue || strong_math(s, *p) || (compact && verified_fragment(&block, s, *p))
            }) {
                if rescue {
                    block.block_type = BlockType::Image;
                    block.text = format!("assets/p{}_formula_rescue{idx}.png", page.index + 1);
                }
                if rescue || block.id.contains("_mfd") {
                    recovered.push(block.bbox);
                }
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
            blocks.push(block);
        }
        blocks.retain(|b| {
            if b.is_scan_source()
                || b.id.ends_with("_formula_source")
                || b.id.contains("_mfd")
                || formula_crop(b)
            {
                return true;
            }
            let duplicate_image = b.block_type == BlockType::Image;
            let fragment = (b.block_type == BlockType::Text || b.block_type.is_heading())
                && b.lines.len() <= 1
                && !b
                    .text
                    .split_whitespace()
                    .any(|s| s.chars().filter(|c| c.is_alphabetic()).count() > 4);
            !(duplicate_image || fragment)
                || !recovered
                    .iter()
                    .any(|r| covered(b.bbox, *r) && covered(*r, b.bbox))
        });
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
    fn preserve_prose_across_ocr_spacing_differences() {
        assert_eq!(
            anchored(
                "Using x 2 and y = 2x gives the result.",
                "Using x2 and",
                "gives the result."
            ),
            Some(("Using x 2 and", "y = 2x", "gives the result."))
        );
        assert_eq!(
            anchored("已知 x2 成立", "已知", "成立"),
            Some(("已知", "x2", "成立"))
        );
        assert_eq!(
            anchored("The longer sentence survives", "The", "survives"),
            None
        );
        assert_eq!(anchored("A different suffix", "A", "missing"), None);
    }

    #[test]
    fn retain_short_numbers_unless_supported_by_structural_math() {
        assert!(!strong_math("2025", 0.99));
        assert!(!strong_math(r"\sqrt{3}", 0.6));
        assert!(strong_math(r"6\sqrt{3}", 0.98));
        let mut link = crop("x");
        link.id.push_str("_formula_source");
        assert!(!formula_crop(&link));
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
