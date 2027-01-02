use crate::image_preprocess::{crop_region_rgb, decode_page_image};
use crate::model_manager::ModelManager;
use crate::predictors::{DetectionPredictor, RecognitionPredictor};
use pdf_agent_core::config::ModelConfig;
use pdf_agent_core::providers::traits::{FormulaRecognizer, OcrProvider};
use pdf_agent_core::schema::bbox::BBox;
use pdf_agent_core::schema::char::Char;
use pdf_agent_core::schema::line::Line;
use pdf_agent_core::schema::span::Span;
use std::sync::Arc;

/// Unified lightweight OCR predictor composing DBNet text-line detection (`DetectionPredictor`)
/// and single-pass CTC recognition (`RecognitionPredictor`) over a shared `ModelManager`.
pub struct OcrPredictor {
    manager: Arc<ModelManager>,
    detector: DetectionPredictor,
    recognizer: RecognitionPredictor,
}

impl OcrPredictor {
    pub fn new() -> Self {
        Self::with_config(ModelConfig::default())
    }

    pub fn with_config(config: ModelConfig) -> Self {
        let manager = Arc::new(ModelManager::from_config(config));
        Self::with_manager(manager)
    }

    pub fn with_manager(manager: Arc<ModelManager>) -> Self {
        let detector = DetectionPredictor::with_manager(manager.clone());
        let recognizer = RecognitionPredictor::with_manager(manager.clone());
        Self {
            manager,
            detector,
            recognizer,
        }
    }
}

impl Default for OcrPredictor {
    fn default() -> Self {
        Self::new()
    }
}

impl OcrProvider for OcrPredictor {
    fn formula_recognizer(&self) -> pdf_agent_core::Result<Option<Box<dyn FormulaRecognizer>>> {
        let dir = self.manager.models_dir().join("formula");
        if !dir.is_dir() || std::env::var("PDF_AGENT_FORMULA_OCR").as_deref() == Ok("off") {
            return Ok(None);
        }
        Ok(Some(Box::new(super::formula::Pix2Text::load(&dir, self.manager.clone())?)))
    }

    fn recognize_text(
        &self,
        page_image: &[u8],
        width: u32,
        height: u32,
    ) -> pdf_agent_core::Result<Vec<Line>> {
        let mut batch = self.recognize_regions_batch(&[(page_image, width, height)])?;
        Ok(batch.pop().unwrap_or_default())
    }

    /// Stage-first batch OCR across a chunk of page/region images:
    /// 1. Unloads layout session once (if `lazy_unload_ocr`).
    /// 2. Runs DBNet detection across all regions while `detection_session` stays hot, then unloads it once.
    /// 3. Runs width-bucketed batched CTC recognition across all text-line crops in the chunk while
    ///    `recognition_session` stays hot, then unloads it once.
    fn recognize_regions_batch(
        &self,
        regions: &[(&[u8], u32, u32)],
    ) -> pdf_agent_core::Result<Vec<Vec<Line>>> {
        if regions.is_empty() {
            return Ok(Vec::new());
        }

        let mut all_lines: Vec<Vec<Line>> = (0..regions.len()).map(|_| Vec::new()).collect();

        // Release layout session ONCE before loading OCR sessions so Layout, Detection, and
        // Recognition never overlap in RAM.
        if self.manager.config().lazy_unload_ocr {
            self.manager.release_layout_session();
        }

        struct PendingCrop {
            region_idx: usize,
            det_conf: f32,
            crop: image::RgbImage,
            clamped_bbox: BBox,
        }

        let mut pending_crops: Vec<PendingCrop> = Vec::new();

        // Stage A: DBNet text-line detection across all regions in the chunk
        for (region_idx, &(page_image, width, height)) in regions.iter().enumerate() {
            let Ok(img) = decode_page_image(page_image, width, height) else {
                continue;
            };
            let target_w = width.max(1) as f64;
            let target_h = height.max(1) as f64;

            let mut det_boxes = self.detector.detect_rgb(&img, target_w, target_h);
            // When invoked on an already-cropped single line or small snippet where DBNet yields
            // no sub-boxes, fall back to recognizing the snippet directly.
            if det_boxes.is_empty() && img.height() <= 96 && img.width() > img.height() {
                det_boxes.push(crate::types::detection_box::DetectionBox {
                    x0: 0.0,
                    y0: 0.0,
                    x1: target_w,
                    y1: target_h,
                    confidence: 0.85,
                    label: crate::types::detection_box::DetectionLabel::TextLine,
                });
            }

            for dbox in det_boxes {
                let line_bbox = BBox::new(dbox.x0, dbox.y0, dbox.x1, dbox.y1);
                if let Some((crop, clamped_bbox)) =
                    crop_region_rgb(&img, &line_bbox, target_w, target_h, 2)
                {
                    pending_crops.push(PendingCrop {
                        region_idx,
                        det_conf: dbox.confidence,
                        crop,
                        clamped_bbox,
                    });
                }
            }
        }

        // Release DBNet detection session ONCE before loading recognition weights
        if self.manager.config().lazy_unload_ocr {
            self.manager.release_detection_session();
        }

        // Stage B: Width-bucketed batched CTC recognition across all crops in the chunk
        if !pending_crops.is_empty() {
            let crop_refs: Vec<(&image::RgbImage, BBox)> = pending_crops
                .iter()
                .map(|pc| (&pc.crop, pc.clamped_bbox))
                .collect();
            let rec_results = self.recognizer.recognize_rgb_crops_batch(&crop_refs);

            for (pc, rec) in pending_crops.into_iter().zip(rec_results) {
                let trimmed = rec.text.trim();
                if trimmed.is_empty() {
                    continue;
                }

                let chars: Vec<Char> = rec
                    .char_boxes
                    .into_iter()
                    .map(|cb| Char::new(cb.character, BBox::new(cb.x0, cb.y0, cb.x1, cb.y1)))
                    .collect();

                let est_font_size = (pc.clamped_bbox.height() * 0.75).clamp(8.0, 36.0);
                let font_tag = format!("OCR(conf={:.2})", rec.confidence * pc.det_conf);
                let span = Span::new(
                    trimmed.to_string(),
                    font_tag,
                    est_font_size,
                    pc.clamped_bbox,
                    chars,
                );
                if let Some(slot) = all_lines.get_mut(pc.region_idx) {
                    slot.push(Line::new(vec![span], pc.clamped_bbox));
                }
            }
        }

        // Release heavy recognition weights ONCE at end of chunk
        if self.manager.config().lazy_unload_ocr {
            self.recognizer.release_session();
        }

        Ok(all_lines)
    }
}
