use super::EquationProcessor;
use crate::schema::{bbox::BBox, line::Line};

struct Row {
    text: String,
    bounds: BBox,
}

fn center_y(line: &Line) -> f64 {
    (line.bbox.y0 + line.bbox.y1) * 0.5
}

// PDFium can emit a denominator, numerator and two runs on the fraction
// baseline in different orders (especially with tall parentheses). Require
// vertical separation, a shared axis and a real horizontal gap in that row.
fn inline_fraction(lines: &[Line]) -> Option<String> {
    let [a, b, c, d] = lines else { return None };
    let mut group = [a, b, c, d];
    group.sort_by(|a, b| center_y(a).total_cmp(&center_y(b)));
    let [num, lhs, rhs, den] = group;
    let h = num.bbox.height().max(den.bbox.height());
    let dy = center_y(den) - center_y(num);
    let dx = (num.bbox.x0 + num.bbox.x1 - den.bbox.x0 - den.bbox.x1).abs() * 0.5;
    let axis = (center_y(num) + center_y(den)) * 0.5;
    if h <= 0.
        || dy < h * 0.85
        || dy > h * 2.2
        || dx > h * 0.8
        || [lhs, rhs]
            .iter()
            .any(|l| (center_y(l) - axis).abs() > h * 0.32)
        || [num, den]
            .iter()
            .any(|l| l.spans.is_empty() || l.text().contains(['=', '√']))
    {
        return None;
    }

    let left_edge = num.bbox.x0.min(den.bbox.x0);
    let right_edge = num.bbox.x1.max(den.bbox.x1);
    let mut before = Vec::new();
    let mut after = Vec::new();
    for span in lhs.spans.iter().chain(&rhs.spans) {
        if span.bbox.x1 <= left_edge + h * 0.15 {
            before.push(span);
        } else if span.bbox.x0 >= right_edge - h * 0.15 {
            after.push(span);
        } else {
            return None;
        }
    }
    before.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    after.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    if left_edge - before.last()?.bbox.x1 > h || after.first()?.bbox.x0 - right_edge > h {
        return None;
    }
    let prefix = EquationProcessor::render_spans(before.into_iter());
    let suffix = EquationProcessor::render_spans(after.into_iter());
    let top = EquationProcessor::math_run(num);
    let bottom = EquationProcessor::math_run(den);
    if top.is_empty() || bottom.is_empty() || prefix.ends_with('√') {
        return None;
    }
    Some(format!(r"{prefix} \frac{{{top}}}{{{bottom}}} {suffix}"))
}

// A fraction on the left of an inequality has no prefix. Require an
// adjacent operator, and matching centers of numerator and denominator.
fn leading_fraction(lines: &[Line]) -> Option<String> {
    let [num, rhs, den] = lines else { return None };
    let h = rhs.bbox.height();
    let gap = rhs.bbox.x0 - num.bbox.x1.max(den.bbox.x1);
    let tail = EquationProcessor::math_run(rhs);
    if h <= 0.0
        || gap < 0.
        || gap > h
        || relation(&tail) != Some(0)
        || (num.bbox.x0 + num.bbox.x1 - den.bbox.x0 - den.bbox.x1).abs() > h
        || [num, den]
            .iter()
            .any(|l| l.spans.is_empty() || relation(&l.text()).is_some())
        || !(0.35 * h..=1.2 * h).contains(&(center_y(rhs) - center_y(num)))
        || !(0.35 * h..=1.2 * h).contains(&(center_y(den) - center_y(rhs)))
    {
        return None;
    }
    Some(format!(
        r"\frac{{{}}}{{{}}} {tail}",
        EquationProcessor::math_run(num),
        EquationProcessor::math_run(den)
    ))
}

fn visual_row(lines: &[Line]) -> Option<(Row, usize)> {
    let (text, count) = if let Some(text) = lines.get(..4).and_then(inline_fraction) {
        (text, 4)
    } else if let Some(text) = lines.get(..3).and_then(leading_fraction) {
        (text, 3)
    } else if let Some(text) = lines.get(..2).and_then(EquationProcessor::shared_baseline) {
        (text, 2)
    } else {
        (EquationProcessor::math_run(lines.first()?), 1)
    };
    let bounds = lines
        .get(..count)?
        .iter()
        .map(|l| l.bbox)
        .reduce(|a, b| a.merge(&b))?;
    Some((Row { text, bounds }, count))
}

fn relation(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, ch) in text.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            _ if depth == 0 => {
                let rest = text.get(i..)?;
                if matches!(ch, '=' | '≤' | '≥' | '≈' | '<' | '>')
                    || [r"\leq", r"\geq", r"\approx", r"\lesssim", r"\equiv"]
                        .iter()
                        .any(|op| rest.starts_with(op))
                {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn take_label(text: &str) -> (&str, &str) {
    if let Some((label, rest)) = text.split_once(") ") {
        if let Some(id) = label.strip_prefix('(') {
            if id.starts_with(|c: char| c.is_ascii_digit())
                && id.chars().all(|c| c.is_ascii_digit() || c == '.')
            {
                return (id, rest);
            }
        }
    }
    ("", text)
}

pub(super) fn reconstruct(mut lines: &[Line]) -> Option<String> {
    let mut rows = Vec::new();
    let mut prev: Option<BBox> = None;
    let mut independent_rows = true;
    while !lines.is_empty() {
        let (row, count) = visual_row(lines)?;
        if row.text.contains(['&', '$']) || row.text.contains(r"\\") {
            return None;
        }
        if let Some(last) = prev {
            let gap = row.bounds.y0 - last.y1;
            independent_rows &= (row.bounds.x0 - last.x0).abs() <= 0.5 * last.height();
            let h = row.bounds.height().min(last.height());
            if gap < -0.3 * h || gap > 1.5 * h {
                return None;
            }
        }
        prev = Some(row.bounds);
        rows.push(row.text);
        lines = lines.get(count..)?;
    }
    if rows.len() == 1 {
        return rows.pop().filter(|s| s.contains(r"\frac{"));
    }
    let definitions = independent_rows && rows.iter().all(|s| s.contains(r"\frac{"));
    let mut aligned = Vec::new();
    for (i, text) in rows.iter().enumerate() {
        let (label, body) = take_label(text);
        // Stacked definitions such as alpha = ... , beta = ... must
        // share a left margin. Do not combine adjacent independent columns.
        let next_definition = definitions && i > 0 && relation(body).is_some_and(|at| at > 0);
        let mut step = if i == 0 || next_definition {
            let at = relation(body)?;
            let (left, right) = body.split_at(at);
            if left.trim().is_empty() {
                return None;
            }
            format!("{} &{}", left.trim_end(), right)
        } else if relation(body) == Some(0) {
            format!("&{body}")
        } else if body.starts_with(['+', '-', '−']) || body.starts_with(r"\times") {
            format!(r"&\quad {body}")
        } else {
            return None;
        };
        if !label.is_empty() {
            step.push_str(&format!(r" \quad ({label})"));
        }
        aligned.push(step);
    }
    Some(format!(
        "\\begin{{aligned}}\n{}\n\\end{{aligned}}",
        aligned.join(" \\\\\n")
    ))
}
