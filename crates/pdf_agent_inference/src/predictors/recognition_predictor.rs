use crate::image_preprocess::{
    ctc_scaled_width, decode_image, normalize_ctc_batch_nchw, normalize_ctc_line_nchw,
};
use crate::model_manager::ModelManager;
use crate::postprocess::ctc_greedy_decode;
use crate::types::recognition_result::RecognitionResult;
use image::RgbImage;
use ort::session::Session;
use ort::value::Value;
use pdf_agent_core::config::ModelConfig;
use pdf_agent_core::schema::bbox::BBox;
use std::sync::Arc;

const REC_TARGET_H: u32 = 48;
const REC_MAX_W: u32 = 1600;
const REC_MAX_BATCH: usize = 8;

pub struct RecognitionPredictor {
    manager: Arc<ModelManager>,
}

impl RecognitionPredictor {
    pub fn new() -> Self {
        Self::with_manager(Arc::new(ModelManager::from_config(ModelConfig::default())))
    }

    pub fn with_manager(manager: Arc<ModelManager>) -> Self {
        Self { manager }
    }

    pub fn recognize_crop(&self, crop_image: &[u8]) -> RecognitionResult {
        if crop_image.is_empty() {
            return RecognitionResult {
                text: String::new(),
                confidence: 1.0,
                char_boxes: vec![],
            };
        }

        match decode_image(crop_image) {
            Ok(rgb) => {
                let bbox = BBox::new(0.0, 0.0, rgb.width() as f64, rgb.height() as f64);
                self.recognize_rgb_crop(&rgb, &bbox)
            }
            Err(_) => Self::empty_result(),
        }
    }

    /// Runs single-pass lightweight CTC recognition (e.g., PP-OCRv5 `[1, 3, 48, W]` -> `[1, T, V]`),
    /// avoiding heavy autoregressive encoder-decoder loops without KV cache.
    pub fn recognize_rgb_crop(&self, crop: &RgbImage, line_bbox: &BBox) -> RecognitionResult {
        if crop.width() == 0 || crop.height() == 0 {
            return Self::empty_result();
        }

        let dict = self.manager.get_ocr_dictionary();
        let mut lock = match self.manager.get_recognition_session() {
            Ok(guard) => guard,
            Err(_) => return Self::empty_result(),
        };
        let Some((session, _)) = &mut *lock else {
            return Self::empty_result();
        };

        Self::run_single_crop(session, crop, line_bbox, &dict)
    }

    /// Width-bucketed batch CTC recognition across multiple text-line crops.
    /// Acquires the ONNX session once, sorts crops by aspect width to minimize right-padding,
    /// runs `[B, 3, 48, W_bucket]` batches (`B <= 8`), and transparently falls back to single-crop
    /// execution if an ONNX model has a static `batch == 1` input signature.
    pub fn recognize_rgb_crops_batch(&self, items: &[(&RgbImage, BBox)]) -> Vec<RecognitionResult> {
        if items.is_empty() {
            return Vec::new();
        }

        let mut results: Vec<RecognitionResult> =
            (0..items.len()).map(|_| Self::empty_result()).collect();

        let dict = self.manager.get_ocr_dictionary();
        let mut lock = match self.manager.get_recognition_session() {
            Ok(guard) => guard,
            Err(_) => return results,
        };
        let Some((session, _)) = &mut *lock else {
            return results;
        };

        // Sort valid indices by scaled width so similar-width lines batch together cleanly
        let mut valid_indices: Vec<(usize, u32)> = items
            .iter()
            .enumerate()
            .filter(|(_, (img, _))| img.width() > 0 && img.height() > 0)
            .map(|(idx, (img, _))| (idx, ctc_scaled_width(img, REC_TARGET_H, REC_MAX_W)))
            .collect();
        valid_indices.sort_by_key(|&(_, w)| w);

        let mut pos = 0usize;
        while pos < valid_indices.len() {
            let min_w = valid_indices[pos].1;
            let width_ceiling = (min_w.saturating_mul(3) / 2).max(min_w.saturating_add(64));
            let mut end = pos + 1;
            while end < valid_indices.len()
                && (end - pos) < REC_MAX_BATCH
                && valid_indices[end].1 <= width_ceiling
            {
                end += 1;
            }

            let bucket = &valid_indices[pos..end];
            if bucket.len() == 1 {
                let idx = bucket[0].0;
                let (crop, bbox) = items[idx];
                results[idx] = Self::run_single_crop(session, crop, &bbox, &dict);
            } else {
                let bucket_crops: Vec<&RgbImage> = bucket.iter().map(|&(i, _)| items[i].0).collect();
                let (input_array, scaled_widths, batch_w) =
                    normalize_ctc_batch_nchw(&bucket_crops, REC_TARGET_H, REC_MAX_W);

                let batch_ok = Self::run_batch_tensor(
                    session,
                    input_array,
                    bucket,
                    items,
                    &scaled_widths,
                    batch_w,
                    &dict,
                    &mut results,
                );

                if !batch_ok {
                    // Fallback for static-batch ONNX models
                    for &(idx, _) in bucket {
                        let (crop, bbox) = items[idx];
                        results[idx] = Self::run_single_crop(session, crop, &bbox, &dict);
                    }
                }
            }

            pos = end;
        }

        results
    }

    #[allow(clippy::too_many_arguments)]
    fn run_batch_tensor(
        session: &mut Session,
        input_array: ndarray::Array4<f32>,
        bucket: &[(usize, u32)],
        items: &[(&RgbImage, BBox)],
        scaled_widths: &[u32],
        batch_w: u32,
        dict: &[String],
        results: &mut [RecognitionResult],
    ) -> bool {
        let Ok(input_value) = Value::from_array(input_array) else {
            return false;
        };
        let Ok(outputs) = session.run(ort::inputs![input_value]) else {
            return false;
        };
        let Ok(output_tensor) = outputs[0].try_extract_tensor::<f32>() else {
            return false;
        };

        let shape_slice: &[i64] = output_tensor.0;
        let data: &[f32] = output_tensor.1;
        if shape_slice.len() < 3 {
            return false;
        }

        let out_batch = shape_slice[0].max(0) as usize;
        let time_steps = shape_slice[1].max(0) as usize;
        let vocab_size = shape_slice[2].max(0) as usize;
        if out_batch < bucket.len() || time_steps == 0 || vocab_size <= 1 {
            return false;
        }

        let stride = time_steps.saturating_mul(vocab_size);
        let safe_batch_w = batch_w.max(1) as f64;

        for (b, &(orig_idx, _)) in bucket.iter().enumerate() {
            let start = b.saturating_mul(stride);
            let end = start.saturating_add(stride);
            let Some(item_slice) = data.get(start..end) else {
                return false;
            };
            let sw = scaled_widths.get(b).copied().unwrap_or(batch_w).min(batch_w) as f64;
            let eff_steps = (((time_steps as f64) * (sw / safe_batch_w)).ceil() as usize)
                .clamp(1, time_steps);
            let eff_end = eff_steps.saturating_mul(vocab_size).min(item_slice.len());
            if let Some(trimmed_slice) = item_slice.get(..eff_end) {
                let (_, bbox) = items[orig_idx];
                results[orig_idx] =
                    ctc_greedy_decode(trimmed_slice, eff_steps, vocab_size, dict, &bbox);
            }
        }
        true
    }

    fn run_single_crop(
        session: &mut Session,
        crop: &RgbImage,
        line_bbox: &BBox,
        dict: &[String],
    ) -> RecognitionResult {
        let input_array = normalize_ctc_line_nchw(crop, REC_TARGET_H, REC_MAX_W);
        let Ok(input_value) = Value::from_array(input_array) else {
            return Self::empty_result();
        };
        let Ok(outputs) = session.run(ort::inputs![input_value]) else {
            return Self::empty_result();
        };
        let Ok(output_tensor) = outputs[0].try_extract_tensor::<f32>() else {
            return Self::empty_result();
        };

        let shape_slice: &[i64] = output_tensor.0;
        let data: &[f32] = output_tensor.1;
        if shape_slice.len() < 3 {
            return Self::empty_result();
        }

        let time_steps = shape_slice[1].max(0) as usize;
        let vocab_size = shape_slice[2].max(0) as usize;
        ctc_greedy_decode(data, time_steps, vocab_size, dict, line_bbox)
    }

    fn empty_result() -> RecognitionResult {
        RecognitionResult {
            text: String::new(),
            confidence: 0.0,
            char_boxes: vec![],
        }
    }

    pub fn release_session(&self) {
        self.manager.release_ocr_session();
    }
}

impl Default for RecognitionPredictor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_recognition_predictor() {
        let predictor = RecognitionPredictor::new();
        let res = predictor.recognize_crop(&[]);
        assert_eq!(res.confidence, 1.0);
    }
}
