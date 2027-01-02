//! Verify multiline display math from the pixels, not CTC line breaks.
//! A fraction, subscript or radical may itself occupy several OCR lines.
use crate::pipeline::cancel_token::CancelToken;
use crate::providers::traits::{FormulaRecognizer, PageImage};
use crate::schema::{bbox::BBox, block::Block, block_type::BlockType, line::Line};
use crate::Result;

fn prose(line: &Line) -> bool {
    let text = line.text();
    if text.contains(['=', '∫', '∑', '√']) {
        return false;
    }
    text.split_whitespace()
        .filter(|word| word.chars().filter(|c| c.is_alphabetic()).count() >= 3)
        .count()
        >= 3
        || text
            .chars()
            .filter(|c| matches!(c, '\u{4e00}'..='\u{9fff}'))
            .count()
            >= 8
}

// A full-width OCR line can be assigned to the equation immediately above
// or below it. Return it to the reading order before expanding math crops.
pub(super) fn detach_prose(blocks: &mut Vec<Block>) {
    let mut separated = Vec::new();
    for mut block in std::mem::take(blocks) {
        if !super::formula_ocr::formula_crop(&block) || block.lines.len() < 2 {
            separated.push(block);
            continue;
        }
        let math = block
            .lines
            .iter()
            .filter(|line| !prose(line))
            .map(|l| l.bbox)
            .reduce(|a, b| a.merge(&b));
        let Some(math) = math else {
            separated.push(block);
            continue;
        };
        let mut below = Vec::new();
        let mut keep = Vec::new();
        for (idx, line) in std::mem::take(&mut block.lines).into_iter().enumerate() {
            let r = line.bbox;
            if !prose(&line) || (r.y0 < math.y1 && r.y1 > math.y0) {
                keep.push(line);
                continue;
            }
            let text = Block::new(
                format!("{}_prose{idx}", block.id),
                r,
                BlockType::Text,
                line.text(),
                vec![line],
            )
            .with_needs_review(true);
            if r.y1 <= math.y0 {
                block.bbox.y0 = block.bbox.y0.max(r.y1);
                separated.push(text);
            } else {
                block.bbox.y1 = block.bbox.y1.min(r.y0);
                below.push(text);
            }
        }
        block.lines = keep;
        separated.push(block);
        separated.extend(below);
    }
    *blocks = separated;
}

fn ink_rows(crop: &PageImage, scale: f64) -> Vec<BBox> {
    let mut rows: Vec<BBox> = vec![];
    let gap = (scale * 5.).round();
    for (y, row) in crop.bytes.chunks_exact(crop.width as usize * 4).enumerate() {
        let mut dark = row
            .chunks_exact(4)
            .enumerate()
            .filter(|(_, px)| px[1] < 165);
        let Some((left, _)) = dark.next() else {
            continue;
        };
        let Some((right, _)) = dark.next_back() else {
            continue;
        };
        let band = BBox::new(left as f64, y as f64, (right + 1) as f64, (y + 1) as f64);
        if let Some(last) = rows.last_mut().filter(|b| band.y0 - b.y1 <= gap) {
            *last = last.merge(&band);
        } else {
            rows.push(band);
        }
    }
    rows.retain(|b| b.height() >= scale * 5. && b.width() >= scale * 9.);
    rows
}

// Require two parallel horizontal strokes at the start of every continuation.
// This prevents folding adjacent independent equations into one display.
fn starts_equal(crop: &PageImage, r: BBox, scale: f64) -> bool {
    let start = r.x0 as usize;
    let mut runs = 0;
    let mut inside = false;
    for y in r.y0 as usize..r.y1 as usize {
        let x = (y * crop.width as usize + start) * 4;
        let width = (r.width().min(22. * scale)) as usize;
        let len = crop.bytes[x..x + width * 4]
            .chunks_exact(4)
            .skip_while(|p| p[1] > 170)
            .take_while(|p| p[1] <= 170)
            .count();
        let bar = len as f64 >= scale * 6.0;
        if bar && !inside {
            runs += 1;
        }
        inside = bar;
    }
    runs == 2
}

pub(super) fn joint_crop(
    block: &Block,
    next: Option<&Block>,
    image: &PageImage,
    width: f64,
    height: f64,
) -> Option<(PageImage, BBox)> {
    let next = next.filter(|b| super::formula_ocr::formula_crop(b))?;
    let gap = next.bbox.y0 - block.bbox.y1;
    let overlap = next.bbox.x0 < block.bbox.x1 && next.bbox.x1 > block.bbox.x0;
    if !overlap || !(-18.0..=26.0).contains(&gap) || next.bbox.y1 <= block.bbox.y1 {
        return None;
    }
    let union = block.bbox.merge(&next.bbox);
    let (crop, _) = image.crop_rgba(width, height, union, 3.)?;
    Some((crop, union))
}

// Align only at a top-level equality, never the index of a sum.
fn equality(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut chars = s.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            '=' if depth == 0 => return Some((s.get(..i)?, s.get(i + 1..)?)),
            _ => {}
        }
    }
    None
}

pub(super) fn aligned(
    crop: &PageImage,
    scale: f64,
    model: &mut dyn FormulaRecognizer,
    cancel: &CancelToken,
) -> Result<Option<(String, f32)>> {
    if f64::from(crop.height) < scale * 24. {
        return Ok(None);
    }
    let rows = ink_rows(crop, scale);
    if !(2..=6).contains(&rows.len()) || !rows.iter().skip(1).all(|r| starts_equal(crop, *r, scale))
    {
        return Ok(None);
    }
    let mut lines = vec![];
    let mut confidence = 1f32;
    for (i, r) in rows.into_iter().enumerate() {
        let Some((part, _)) = crop.crop_rgba(crop.width.into(), crop.height.into(), r, scale * 2.5)
        else {
            return Ok(None);
        };
        let Some((latex, score)) = super::formula_ocr::predict(model, &part, cancel)? else {
            return Ok(None);
        };
        if score < 0.9
            || latex.contains('&')
            || latex.contains("\\begin")
            || latex.contains("\\text{")
        {
            return Ok(None);
        }
        let Some((lhs, rhs)) = equality(&latex) else {
            return Ok(None);
        };
        if (i == 0) == lhs.is_empty() || rhs.is_empty() {
            return Ok(None);
        }
        confidence = confidence.min(score);
        lines.push(format!("{lhs}&={rhs}"));
    }
    Ok(Some((
        format!(
            "\\begin{{aligned}}\n{}\n\\end{{aligned}}",
            lines.join(" \\\\\n")
        ),
        confidence,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::span::Span;
    fn line(y: f64, text: &str) -> Line {
        let b = BBox::new(20., y, 180., y + 12.);
        Line::new(
            vec![Span::new(text.into(), "OCR".into(), 10., b, vec![])],
            b,
        )
    }

    #[test]
    fn detach_only_separated_prose_and_preserve_rows() {
        let mut blocks = vec![Block::new(
            "eq".into(),
            BBox::new(0., 0., 200., 100.),
            BlockType::Image,
            "assets/p1_formula1.png".into(),
            vec![
                line(1., "Expand the square below."),
                line(32., "x + y"),
                line(52., "= x2"),
                line(86., "The last term vanishes."),
            ],
        )];
        detach_prose(&mut blocks);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].text, "Expand the square below.");
        assert_eq!(blocks[1].lines.len(), 2);
        assert_eq!(blocks[2].text, "The last term vanishes.");
        assert!(!blocks[1].bbox.overlaps(&blocks[0].bbox));
        assert!(!blocks[1].bbox.overlaps(&blocks[2].bbox));

        let img = PageImage {
            width: 200,
            height: 100,
            bytes: vec![255; 80000],
        };
        assert!(joint_crop(&blocks[1], blocks.get(2), &img, 200., 100.).is_none());
    }

    #[test]
    fn script_equality_is_not_an_alignment_point() {
        assert_eq!(
            equality(r"\sum_{k=1}^n k=S"),
            Some((r"\sum_{k=1}^n k", "S"))
        );
        assert_eq!(equality(r"\sum_{k=1}^n k"), None);
        assert_eq!(equality("=2"), Some(("", "2")));
    }
}
