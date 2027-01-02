//! Optional local Screen2TeX-Student-104M backend for handwritten scans.
//! The user supplies the weights separately. See models/README.md for the
//! specific revision, runtime contract and non-commercial licensing conditions.
use crate::ort_session::create_session_with_opt;
use image::{imageops, GrayImage, RgbImage};
use ort::{
    session::{Session, SessionInputValue},
    value::{DynValue, Tensor},
};
use pdf_agent_core::{pipeline::cancel_token::CancelToken, Error, Result};
use std::path::Path;

pub(super) struct Handwriting {
    encoder: Session,
    decoder: Session,
    vocabulary: Vec<String>,
}

fn error(e: impl std::fmt::Display) -> Error {
    Error::Inference(format!("Screen2TeX: {e}"))
}

fn prepare(rgb: &RgbImage, area: f64) -> Option<ndarray::Array4<f32>> {
    let mut gray = GrayImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let [r, g, b] = rgb.get_pixel(x, y).0.map(u32::from);
        image::Luma([((299 * r + 587 * g + 114 * b + 500) / 1000) as u8])
    });
    if gray.width().min(gray.height()) < 2 {
        return None;
    }
    let mut border = Vec::new();
    let (w, h) = gray.dimensions();
    for x in 0..w {
        border.extend([gray[(x, 0)][0], gray[(x, h - 1)][0]]);
    }
    for y in 0..h {
        border.extend([gray[(0, y)][0], gray[(w - 1, y)][0]]);
    }
    let mid = border.len() / 2;
    let bg = *border.select_nth_unstable(mid).1;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in gray.enumerate_pixels() {
        if p[0].abs_diff(bg) > 48 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let margin = (x1 - x0).min(y1 - y0) / 10 + 2;
    x0 = x0.saturating_sub(margin);
    y0 = y0.saturating_sub(margin);
    let w = (x1 + margin).min(w) - x0;
    let h = (y1 + margin).min(h) - y0;
    gray = imageops::crop_imm(&gray, x0, y0, w, h).to_image();
    let (w, h) = (w as f64, h as f64);
    let scale = (area / (w * h)).sqrt().min(3.).max(32. / h).min(1600. / w);
    let w = (w * scale).round_ties_even().max(1.) as u32;
    let h = (h * scale).round_ties_even().max(1.) as u32;
    if h > 1024 {
        return None;
    }
    let resized = imageops::resize(&gray, w, h, imageops::FilterType::Triangle);
    Some(ndarray::Array4::from_shape_fn(
        (
            1,
            1,
            h.next_multiple_of(16) as usize,
            w.next_multiple_of(16) as usize,
        ),
        |(_, _, y, x)| {
            let p = resized
                .get_pixel_checked(x as u32, y as u32)
                .map_or(bg, |v| v[0]);
            f32::from(p) / 127.5 - 1.
        },
    ))
}

fn join(tokens: &[&str]) -> Option<String> {
    let mut bytes = vec![];
    let mut command = false;
    for &s in tokens {
        if command && s.starts_with(|c: char| c.is_ascii_alphabetic()) {
            bytes.push(b' ');
        }
        command = s
            .strip_prefix('\\')
            .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic()));
        if s == "<sp>" {
            bytes.push(b' ');
        } else if let Some(code) = s.strip_prefix("<0x").and_then(|t| t.strip_suffix('>')) {
            bytes.push(u8::from_str_radix(code, 16).ok()?);
        } else {
            bytes.extend_from_slice(s.as_bytes());
        }
    }
    String::from_utf8(bytes).ok()
}

// The decoder sometimes spells "lim" as three ordinary variables. Only
// restore the operator at a token boundary with an explicit approach index.
fn limit_operator(s: String) -> String {
    let Some((before, after)) = s.split_once("lim_{") else {
        return s;
    };
    if before.ends_with(|c: char| c.is_ascii_alphabetic() || c == '\\') {
        return s;
    }
    if after
        .split_once('}')
        .is_some_and(|(index, _)| index.contains("\\to") || index.contains("\\rightarrow"))
    {
        return format!("{before}\\lim_{{{after}");
    }
    s
}

impl Handwriting {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let vocab: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path.join("vocab.json"))?)?;
        let vocabulary: Vec<String> = serde_json::from_value(vocab["tokens"].clone())?;
        if vocabulary.len() != 1003 {
            return Err(error("wrong vocabulary"));
        }
        Ok(Self {
            encoder: create_session_with_opt(&path.join("encoder.int8.onnx"), true)
                .map_err(error)?,
            decoder: create_session_with_opt(&path.join("decoder.int8.onnx"), true)
                .map_err(error)?,
            vocabulary,
        })
    }

    pub(super) fn recognize(
        &mut self,
        rgb: &RgbImage,
        cancel: &CancelToken,
    ) -> Result<Option<(String, f32)>> {
        let primary = self.decode(rgb, cancel, 80000.)?;
        if primary
            .as_ref()
            .is_some_and(|(s, p)| *p >= 0.88 && super::formula::valid_latex(s))
        {
            return Ok(primary);
        }
        // Re-sample thin, broken strokes with a wider interpolation footprint.
        // Keep the original unless a complete alternative is measurably better.
        let alternative = match self.decode(rgb, cancel, 42000.) {
            Ok(Some(candidate)) if super::formula::valid_latex(&candidate.0) => candidate,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            _ => return Ok(primary),
        };
        if let Some((text, score)) = &primary {
            if super::formula::valid_latex(text)
                && (alternative.1 < score + 0.01
                    || alternative.0.matches('=').count() < text.matches('=').count())
            {
                return Ok(primary);
            }
        }
        Ok(Some(alternative))
    }

    fn decode(
        &mut self,
        rgb: &RgbImage,
        cancel: &CancelToken,
        area: f64,
    ) -> Result<Option<(String, f32)>> {
        let Some(pixels) = prepare(rgb, area) else {
            return Ok(None);
        };
        let input = Tensor::from_array(pixels).map_err(error)?;
        let encoded = self.encoder.run(ort::inputs![input]).map_err(error)?;
        let mut past: Vec<(String, DynValue)> = vec![];
        for layer in 0..8 {
            for kv in ["k", "v"] {
                let empty =
                    Tensor::from_array(([1, 10, 0, 64], Vec::<f32>::new())).map_err(error)?;
                past.push((format!("past_{kv}{layer}"), empty.into_dyn()));
            }
        }
        let mut tokens = vec![];
        let mut id = 1i64;
        let mut loss = 0.;
        for step in 1..=256 {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let ids = Tensor::from_array(([1, 1], vec![id])).map_err(error)?;
            let mut inputs: Vec<(String, SessionInputValue)> = vec![("ids".into(), ids.into())];
            for (key, value) in encoded.iter() {
                inputs.push((key.to_string(), value.into()));
            }
            inputs.extend(past.drain(..).map(|(name, v)| (name, v.into())));
            let mut out = self.decoder.run(inputs).map_err(error)?;
            let logits = out.get("logits").ok_or_else(|| error("missing logits"))?;
            let (_, scores) = logits.try_extract_tensor::<f32>().map_err(error)?;
            let (best, peak) = scores
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .ok_or_else(|| error("empty logits"))?;
            loss += scores.iter().map(|s| (s - peak).exp()).sum::<f32>().ln();
            if best == 2 {
                let score = (-loss / step as f32).exp();
                return Ok(join(&tokens).map(|text| (limit_operator(text), score)));
            }
            if best < 4 {
                return Ok(None);
            }
            id = best as i64;
            tokens.push(
                self.vocabulary
                    .get(best)
                    .ok_or_else(|| error("bad token"))?
                    .as_str(),
            );
            for layer in 0..8 {
                for kv in ["k", "v"] {
                    let value = out
                        .remove(format!("present_{kv}{layer}"))
                        .ok_or_else(|| error("missing cache"))?;
                    past.push((format!("past_{kv}{layer}"), value));
                }
            }
        }
        Ok(None)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_boundaries_and_utf8() {
        assert_eq!(
            join(&[r"\log", "x", "+", "<0xCE>", "<0xB1>"]),
            Some(r"\log x+α".into())
        );
        assert_eq!(join(&["<0xFF>"]), None);
    }

    #[test]
    fn empty_scan_is_not_a_formula() {
        assert!(prepare(&RgbImage::new(112, 40), 80000.).is_none());
    }
}
