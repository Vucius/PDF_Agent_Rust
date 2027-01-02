use crate::image_preprocess::decode_page_image;
use crate::ort_session::create_session_with_opt;
use image::imageops::{resize, FilterType};
use ort::session::Session;
use ort::value::Tensor;
use pdf_agent_core::pipeline::cancel_token::CancelToken;
use pdf_agent_core::providers::traits::{FormulaRecognizer, PageImage};
use pdf_agent_core::{Error, Result};
use std::path::Path;

const SIDE: usize = 384;
const VOCAB: usize = 1200;
const EOS: i64 = 2;

pub(super) struct Pix2Text {
    ink_dir: Option<std::path::PathBuf>,
    ink: Option<super::handwriting::Handwriting>,
    unload_text: bool,
    text: super::RecognitionPredictor,
    detector: Option<Session>,
    dir: std::path::PathBuf,
    printed: Option<Result<Printed>>,
}

struct Printed {
    encoder: Session,
    decoder: Session,
    tokens: Vec<Vec<u8>>,
}

pub(super) fn inference(e: impl std::fmt::Display) -> Error {
    Error::Inference(format!("Pix2Text-MFR: {e}"))
}

// Invert the ByteLevel alphabet before joining BPE tokens. A UTF-8 character
// can span several tokens, so decoding each token as a string loses symbols.
fn vocabulary(path: &Path) -> Result<Vec<Vec<u8>>> {
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let vocab = json["model"]["vocab"]
        .as_object()
        .ok_or_else(|| inference("missing vocabulary"))?;
    let mut alphabet = std::collections::HashMap::new();
    let mut extra = 256;
    for byte in 0u8..=255 {
        let ch = match byte {
            33..=126 | 161..=172 | 174..=255 => char::from(byte),
            _ => {
                extra += 1;
                char::from_u32(extra - 1).ok_or_else(|| inference("invalid alphabet"))?
            }
        };
        alphabet.insert(ch, byte);
    }
    let mut tokens = vec![vec![]; VOCAB];
    for (token, id) in vocab {
        let slot = id
            .as_u64()
            .and_then(|n| tokens.get_mut(n as usize))
            .ok_or_else(|| inference("invalid token id"))?;
        *slot = token
            .chars()
            .map(|ch| alphabet.get(&ch).copied())
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(|| inference("invalid token"))?;
    }
    if tokens.iter().any(Vec::is_empty) {
        return Err(inference("incomplete vocabulary"));
    }
    Ok(tokens)
}

impl Pix2Text {
    pub(super) fn load(dir: &Path, manager: std::sync::Arc<crate::ModelManager>) -> Result<Self> {
        Ok(Self {
            ink_dir: std::env::var_os("PDF_AGENT_HANDWRITING_DIR")
                .filter(|v| !v.is_empty())
                .map(std::path::PathBuf::from),
            ink: None,
            unload_text: manager.config().lazy_unload_ocr,
            text: super::RecognitionPredictor::with_manager(manager),
            detector: if dir.join("mfd.onnx").is_file() {
                create_session_with_opt(&dir.join("mfd.onnx"), true)
                    .map_err(|e| eprintln!("Formula detection unavailable: {e}"))
                    .ok()
            } else {
                None
            },
            dir: dir.to_owned(),
            printed: None,
        })
    }
}

impl Drop for Pix2Text {
    fn drop(&mut self) {
        if self.unload_text {
            self.text.release_session();
        }
    }
}

impl Printed {
    fn load(dir: &Path) -> Result<Self> {
        Ok(Self {
            tokens: vocabulary(&dir.join("tokenizer.json"))?,
            encoder: create_session_with_opt(&dir.join("encoder_model.onnx"), true)
                .map_err(inference)?,
            decoder: create_session_with_opt(&dir.join("decoder_model.onnx"), true)
                .map_err(inference)?,
        })
    }
}

// Stretch faint strokes using robust black/white points. Blurred edges
// need sharpening only on low contrast crops; leave clean scans unchanged.
fn enhance(rgb: &mut image::RgbImage) {
    let mut histogram = [0usize; 256];
    for p in rgb.pixels() {
        histogram[p[1] as usize] += 1;
    }
    let count = rgb.as_raw().len() / 3;
    let percentile = |target| {
        let mut n = 0;
        histogram
            .iter()
            .position(|c| {
                n += c;
                n > target
            })
            .unwrap_or(255) as i32
    };
    let low = percentile(count / 200);
    let high = percentile(count * 9 / 10);
    let range = high - low;
    if !(20..175).contains(&range) || high < 140 {
        return;
    }
    for value in rgb.as_mut() {
        *value = ((i32::from(*value) - low) * 255 / range).clamp(0, 255) as u8;
    }
    *rgb = image::imageops::unsharpen(rgb, 2., 4);
}

impl FormulaRecognizer for Pix2Text {
    fn detect(
        &mut self,
        image: &PageImage,
        width: f64,
        height: f64,
    ) -> Result<Vec<pdf_agent_core::providers::traits::FormulaRegion>> {
        match &mut self.detector {
            Some(detector) => super::formula_detection::detect(detector, image, width, height),
            None => Ok(Vec::new()),
        }
    }

    fn read_fragment(&self, image: &PageImage) -> Option<String> {
        let rgb = decode_page_image(&image.bytes, image.width, image.height).ok()?;
        let bounds = pdf_agent_core::schema::bbox::BBox::new(
            0.,
            0.,
            image.width as f64,
            image.height as f64,
        );
        let rec = self.text.recognize_rgb_crop(&rgb, &bounds);
        (rec.confidence >= 0.65 && !rec.text.trim().is_empty()).then_some(rec.text)
    }

    fn recognize(
        &mut self,
        image: &PageImage,
        cancel: &CancelToken,
    ) -> Result<Option<(String, f32)>> {
        let mut rgb =
            decode_page_image(&image.bytes, image.width, image.height).map_err(inference)?;
        enhance(&mut rgb);
        if let Some(dir) = self.ink_dir.take() {
            self.ink = super::handwriting::Handwriting::load(&dir)
                .map_err(|e| eprintln!("Handwriting model unavailable: {e}"))
                .ok();
        }
        if let Some(model) = &mut self.ink {
            match model.recognize(&rgb, cancel) {
                Ok(Some((s, score))) if score >= 0.80 && valid_latex(&s) => {
                    return Ok(Some((s, score)))
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(err) => {
                    eprintln!("Handwriting inference unavailable: {err}");
                    self.ink = None;
                }
                _ => {}
            }
        }
        // A scan without formulas only needs detection. Handwriting sessions
        // need the printed decoder only if a prediction requires fallback.
        match self.printed.get_or_insert_with(|| Printed::load(&self.dir)) {
            Ok(model) => model.recognize(&rgb, cancel),
            Err(e) => Err(inference(e)),
        }
    }
}

impl Printed {
    fn recognize(
        &mut self,
        rgb: &image::RgbImage,
        cancel: &CancelToken,
    ) -> Result<Option<(String, f32)>> {
        let scaled = resize(rgb, SIDE as u32, SIDE as u32, FilterType::CatmullRom);
        let pixels = ndarray::Array4::from_shape_fn((1, 3, SIDE, SIDE), |(_, channel, y, x)| {
            scaled.get_pixel(x as u32, y as u32)[channel] as f32 / 127.5 - 1.0
        });
        let input = Tensor::from_array(pixels).map_err(inference)?;
        let encoded = self.encoder.run(ort::inputs![input]).map_err(inference)?;
        let hidden = encoded
            .get("last_hidden_state")
            .ok_or_else(|| inference("missing encoder output"))?;
        // This export has no KV cache. Bound decoder work and never emit a truncated prefix.
        let mut ids = vec![EOS];
        let mut bytes = Vec::new();
        let mut loss = 0.0;
        for step in 1..=256 {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let input = Tensor::from_array(([1, ids.len()], ids.clone())).map_err(inference)?;
            let outputs = self
                .decoder
                .run(ort::inputs![input, hidden])
                .map_err(inference)?;
            let logits = outputs
                .get("logits")
                .ok_or_else(|| inference("missing logits"))?;
            let (shape, data) = logits.try_extract_tensor::<f32>().map_err(inference)?;
            if shape.last() != Some(&(VOCAB as i64)) {
                return Err(inference("unexpected vocabulary size"));
            }
            let last = data
                .chunks_exact(VOCAB)
                .next_back()
                .ok_or_else(|| inference("empty logits"))?;
            let (id, peak) = last
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .ok_or_else(|| inference("empty distribution"))?;
            loss += last.iter().map(|x| (x - peak).exp()).sum::<f32>().ln();
            if id as i64 == EOS {
                let score = (-loss / step as f32).exp();
                let text = String::from_utf8(bytes).map_err(inference)?;
                let latex = normalize(text.trim().strip_prefix("\\protect ").unwrap_or(&text));
                return Ok((score >= 0.85 && valid_latex(&latex)).then_some((latex, score)));
            }
            if id == 1 && step == 1 {
                ids.push(1);
                continue;
            }
            if id < 5 {
                return Ok(None);
            }
            bytes.extend_from_slice(&self.tokens[id]);
            ids.push(id as i64);
        }
        Ok(None)
    }
}

// Remove tokenization spaces in math mode, keeping TeX command boundaries.
// Preserve spaces inside prose and escaped spaces verbatim.
fn normalize(s: &str) -> String {
    if s.contains("\\text") || s.replace("\\\\", "").contains("\\ ") {
        return s.trim().to_owned();
    }
    let mut result = String::new();
    let mut chars = s.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_whitespace() || ch == '~' {
            continue;
        }
        result.push(ch);
        if ch != '\\' {
            continue;
        }
        let Some(first) = chars.next() else { break };
        result.push(first);
        if !first.is_ascii_alphabetic() {
            continue;
        }
        while let Some(letter) = chars.next_if(char::is_ascii_alphabetic) {
            result.push(letter);
        }
        while chars.next_if(|c| c.is_whitespace() || *c == '~').is_some() {}
        if chars.peek().is_some_and(char::is_ascii_alphabetic) {
            result.push(' ');
        }
    }
    result.replace("\\operatorname*{lim}", "\\lim")
}

// Check both arguments of a braced fraction, including nested groups.
// A balanced prefix like \frac{x^2} is still an incomplete prediction.
fn group_tail(s: &str) -> Option<&str> {
    let body = s.trim_start().strip_prefix('{')?;
    let mut depth = 0;
    let mut chars = body.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '{' => depth += 1,
            '}' if depth == 0 => {
                return if body.get(..i)?.trim().is_empty() {
                    None
                } else {
                    body.get(i + 1..)
                };
            }
            '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

pub(super) fn valid_latex(s: &str) -> bool {
    if s.is_empty()
        || s.contains(['$', '%', '\0'])
        || s.contains("<!--")
        || s.ends_with(['^', '_', '\\', '=', '+', '-'])
    {
        return false;
    }
    for (index, name) in s.match_indices("\\frac") {
        let Some(args) = s.get(index + name.len()..) else {
            return false;
        };
        if group_tail(args).and_then(group_tail).is_none() {
            return false;
        }
    }
    let mut depth = 0;
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '{' => depth += 1,
            '}' if depth == 0 => return false,
            '}' => depth -= 1,
            _ => {}
        }
    }
    let mut environments = Vec::new();
    for token in s.split('\\').skip(1) {
        let name = token
            .split_once('{')
            .and_then(|(_, rest)| rest.split_once('}'))
            .map(|(n, _)| n);
        if token.starts_with("begin") {
            let Some(name) = name else { return false };
            environments.push(name);
        } else if token.starts_with("end") && (name.is_none() || environments.pop() != name) {
            return false;
        }
    }
    depth == 0 && environments.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretch_faint_strokes_without_altering_clean_scans() {
        let mut faint = image::RgbImage::from_fn(64, 64, |x, _| {
            image::Rgb([if x < 12 { 171 } else { 242 }; 3])
        });
        enhance(&mut faint);
        assert_eq!(faint[(4, 10)][0], 0);
        assert_eq!(faint[(54, 10)][0], 255);
        let clean = faint.clone();
        enhance(&mut faint);
        assert_eq!(faint, clean);
    }

    #[test]
    fn math_spacing_keeps_command_boundaries() {
        assert_eq!(
            normalize(r"\frac { \alpha x } { \sqrt { y } }"),
            r"\frac{\alpha x}{\sqrt{y}}"
        );
        assert_eq!(normalize(r"\text { two words }"), r"\text { two words }");
        assert_eq!(normalize(r"a & = b \\ c & = d"), r"a&=b\\c&=d");
        assert_eq!(
            normalize(r"\operatorname* { l i m } _ { h \to 0 }"),
            r"\lim_{h\to0}"
        );
    }

    #[test]
    fn reject_broken_output() {
        for tex in [
            "",
            "x^",
            "a+b=",
            "a}{",
            r"\frac{1}{x",
            r"\frac{x^{2}}",
            r"\frac{}{2}",
            r"\begin{aligned}x\end{array}",
            "$x$",
        ] {
            assert!(!valid_latex(tex), "{tex}");
        }
        assert!(valid_latex(r"\frac{\frac{1}{2}}{\sqrt{a^{2}+1}}"));
        assert!(valid_latex(r"\begin{aligned}a&=b\\c&=\{x\}\end{aligned}"));
    }
}
