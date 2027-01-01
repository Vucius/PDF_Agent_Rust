use crate::builders::layout_builder::LayoutBuilder;
use crate::builders::line_builder::LineBuilder;
use crate::builders::ocr_builder::OcrBuilder;
use crate::builders::quality_checker::QualityChecker;
use crate::builders::structure_builder::StructureBuilder;
use crate::config::PageRange;
use crate::context::pipeline_context::PipelineContext;
use crate::error::{Error, Result};
use crate::pipeline::cancel_token::CancelToken;
use crate::pipeline::stage::PipelineStage;
use crate::providers::traits::{DocumentProvider, OcrService, PageImage};
use crate::schema::bbox::BBox;
use crate::schema::block::Block;
use crate::schema::document::Document;
use crate::schema::line::Line;
use crate::schema::page::Page;

/// Bounded page chunk size for stage-first execution: keeps peak RAM bounded while
/// eliminating per-page ONNX session load/unload thrashing across multi-page PDFs.
const STAGE_CHUNK_SIZE: usize = 8;

pub trait DocumentBuilder {
    fn build(&self, provider: &dyn DocumentProvider, ctx: &PipelineContext) -> Result<Document>;
}

pub struct TextDocumentBuilder;

struct PendingPage {
    page_idx: usize,
    width: f64,
    height: f64,
    layout_blocks: Vec<Block>,
    lines: Vec<Line>,
    need_full_ocr: bool,
    scan_source: bool,
    regional_boxes: Vec<BBox>,
}

struct OcrTask {
    chunk_pos: usize,
    is_full_page: bool,
    target_box: Option<BBox>,
    image: PageImage,
    region_pts: BBox,
}

impl TextDocumentBuilder {
    // Full-page OCR can return only a title or a few regions. Keep clean native
    // lines outside its coverage; overlapping lines would duplicate the OCR text.
    fn merge_full_ocr(native: &mut Vec<Line>, mut recognized: Vec<Line>) {
        recognized.retain(|line| !line.text().trim().is_empty());
        if recognized.is_empty() {
            return;
        }
        native.retain(|line| {
            !QualityChecker::is_line_garbled(line)
                && !recognized.iter().any(|ocr| {
                    QualityChecker::line_belongs_to_box(&line.bbox, &ocr.bbox)
                        || QualityChecker::line_belongs_to_box(&ocr.bbox, &line.bbox)
                })
        });
        native.append(&mut recognized);
    }

    /// Builds the `Document` AST using chunked stage-first execution (Layout -> Batched OCR -> AST)
    /// while emitting real per-page stage progress and honoring cooperative cancellation.
    pub fn build_with_progress<F>(
        &self,
        provider: &dyn DocumentProvider,
        ctx: &PipelineContext,
        cancel_token: Option<&CancelToken>,
        mut on_progress: F,
    ) -> Result<Document>
    where
        F: FnMut(PipelineStage, usize),
    {
        let page_count = provider.page_count()?;
        let page_range = PageRange::parse(&ctx.config.page_range_spec);
        let ocr_mode = ctx.config.ocr_mode.trim().to_ascii_lowercase();
        let low_conf_thresh = ctx.config.models.low_confidence_threshold;
        let dpi_ocr = ctx.config.models.dpi_ocr.max(96);

        let selected_pages: Vec<usize> = (0..page_count)
            .filter(|&idx| page_range.includes(idx, page_count))
            .collect();

        let mut pages = Vec::with_capacity(selected_pages.len());

        let layout_builder = LayoutBuilder;
        let line_builder = LineBuilder;
        let structure_builder = StructureBuilder;
        let ocr_service = ctx.registry.get::<OcrService>();

        for chunk in selected_pages.chunks(STAGE_CHUNK_SIZE) {
            if cancel_token.is_some_and(|t| t.is_cancelled()) {
                return Err(Error::Cancelled);
            }

            // Stage 1: Native extraction + Layout analysis across the chunk (keeps layout session hot)
            let mut pending_pages: Vec<PendingPage> = Vec::with_capacity(chunk.len());
            for &page_idx in chunk {
                if cancel_token.is_some_and(|t| t.is_cancelled()) {
                    return Err(Error::Cancelled);
                }

                let display_page = page_idx + 1;
                on_progress(PipelineStage::LayoutAnalysis, display_page);
                let (width, height) = provider.page_size(page_idx)?;

                let (layout_blocks, native_lines, need_full_ocr, regional_boxes) =
                    match ocr_mode.as_str() {
                        "vlm" => (Vec::new(), Vec::new(), false, Vec::new()),
                        "always" => {
                            let layout = layout_builder.build_layout(provider, ctx, page_idx);
                            (layout, Vec::new(), true, Vec::new())
                        }
                        "never" => {
                            let native = provider.extract_native_text(page_idx)?;
                            let skip_layout = provider
                                .page_content_summary(page_idx)
                                .is_some_and(|s| QualityChecker::can_skip_layout_fast_path(&native, &s));
                            let layout = if skip_layout {
                                Vec::new()
                            } else {
                                layout_builder.build_layout(provider, ctx, page_idx)
                            };
                            (layout, native, false, Vec::new())
                        }
                        "accurate" => {
                            let layout = layout_builder.build_layout(provider, ctx, page_idx);
                            let native = provider.extract_native_text(page_idx)?;
                            let report = QualityChecker::assess_page(&native, &layout);
                            if report.degrade_full_page {
                                (layout, native, true, Vec::new())
                            } else if !report.uncovered_block_indices.is_empty() {
                                let boxes = report
                                    .uncovered_block_indices
                                    .iter()
                                    .filter_map(|&idx| layout.get(idx).map(|b| b.bbox))
                                    .collect();
                                (layout, native, false, boxes)
                            } else {
                                (layout, native, false, Vec::new())
                            }
                        }
                        _ => {
                            // Default "auto" / "auto+vlm": extract native text first; if PDFium
                            // object pre-check confirms a pure clean digital text page (zero large
                            // images, zero form XObjects, <12 vector paths, clean text), skip
                            // 96-DPI rasterization and ONNX layout for a 50x+ speedup!
                            let native = provider.extract_native_text(page_idx)?;
                            let fast_path_ok = provider
                                .page_content_summary(page_idx)
                                .is_some_and(|s| QualityChecker::can_skip_layout_fast_path(&native, &s));
                            if fast_path_ok {
                                (Vec::new(), native, false, Vec::new())
                            } else {
                                let layout = layout_builder.build_layout(provider, ctx, page_idx);
                                let report = QualityChecker::assess_page(&native, &layout);
                                if report.degrade_full_page {
                                    (layout, native, true, Vec::new())
                                } else if !report.uncovered_block_indices.is_empty() {
                                    let boxes = report
                                        .uncovered_block_indices
                                        .iter()
                                        .filter_map(|&idx| layout.get(idx).map(|b| b.bbox))
                                        .collect();
                                    (layout, native, false, boxes)
                                } else {
                                    (layout, native, false, Vec::new())
                                }
                            }
                        }
                    };

                let scan_source = need_full_ocr
                    && native_lines.is_empty()
                    && provider
                        .page_content_summary(page_idx)
                        .is_some_and(|s| s.large_image_objects > 0)
                    && (ocr_mode != "always"
                        || provider
                            .extract_native_text(page_idx)
                            .is_ok_and(|lines| lines.is_empty()));
                pending_pages.push(PendingPage {
                    scan_source,
                    page_idx,
                    width,
                    height,
                    layout_blocks,
                    lines: native_lines,
                    need_full_ocr,
                    regional_boxes,
                });
            }

            // Stage 2: Collect and batch-run OCR for all full-page / regional targets in this chunk
            if let Some(ref ocr_svc) = ocr_service {
                let mut ocr_tasks: Vec<OcrTask> = Vec::new();
                for (chunk_pos, p) in pending_pages.iter().enumerate() {
                    if cancel_token.is_some_and(|t| t.is_cancelled()) {
                        return Err(Error::Cancelled);
                    }
                    if p.need_full_ocr {
                        on_progress(PipelineStage::Ocr, p.page_idx + 1);
                        if let Ok(img) = provider.render_page(p.page_idx, dpi_ocr) {
                            if img.width > 0 && img.height > 0 {
                                ocr_tasks.push(OcrTask {
                                    chunk_pos,
                                    is_full_page: true,
                                    target_box: None,
                                    image: img,
                                    region_pts: BBox::new(0.0, 0.0, p.width, p.height),
                                });
                            }
                        }
                    } else if !p.regional_boxes.is_empty() {
                        on_progress(PipelineStage::Ocr, p.page_idx + 1);
                        for &rbox in &p.regional_boxes {
                            if let Ok((crop_img, clamped_region)) =
                                provider.render_region(p.page_idx, rbox, dpi_ocr, 4.0)
                            {
                                if crop_img.width > 0 && crop_img.height > 0 {
                                    ocr_tasks.push(OcrTask {
                                        chunk_pos,
                                        is_full_page: false,
                                        target_box: Some(rbox),
                                        image: crop_img,
                                        region_pts: clamped_region,
                                    });
                                }
                            }
                        }
                    }
                }

                if !ocr_tasks.is_empty() {
                    if cancel_token.is_some_and(|t| t.is_cancelled()) {
                        return Err(Error::Cancelled);
                    }
                    let inputs: Vec<(&[u8], u32, u32)> = ocr_tasks
                        .iter()
                        .map(|t| (t.image.bytes.as_slice(), t.image.width, t.image.height))
                        .collect();

                    if let Ok(batch_results) = ocr_svc.recognize_regions_batch(&inputs) {
                        for (task, raw_lines) in ocr_tasks.into_iter().zip(batch_results) {
                            let mapped = OcrBuilder::map_lines_to_region(
                                raw_lines,
                                task.image.width,
                                task.image.height,
                                task.region_pts,
                            );
                            if let Some(page_slot) = pending_pages.get_mut(task.chunk_pos) {
                                if task.is_full_page {
                                    Self::merge_full_ocr(&mut page_slot.lines, mapped);
                                } else if !mapped.is_empty() {
                                    if let Some(tbox) = task.target_box {
                                        page_slot.lines.retain(|l| {
                                            !(QualityChecker::line_belongs_to_box(&l.bbox, &tbox)
                                                && QualityChecker::is_line_garbled(l))
                                        });
                                    }
                                    page_slot.lines.extend(mapped);
                                }
                            }
                        }
                    }
                }
            }

            // Rendering failure, failed inference and missing batch entries must
            // all retain a native fallback, even with an OCR service registered.
            if ocr_mode == "always" {
                for p in &mut pending_pages {
                    if p.lines.is_empty() {
                        p.lines = provider.extract_native_text(p.page_idx)?;
                    }
                }
            }

            // Stage 3: Group lines and assemble structured blocks for each page in the chunk
            for p in pending_pages {
                let grouped = line_builder.group_lines(p.lines);
                let mut blocks = structure_builder.build_structure_with_threshold(
                    p.page_idx,
                    p.layout_blocks,
                    grouped,
                    low_conf_thresh,
                );
                // An unrecognized formula may not have a layout block at all.
                // Keep a link to the full scan without counting it as OCR text.
                if p.scan_source && p.width > 1.0 && p.height > 1.0 {
                    blocks.push(Block::new(
                        format!("p{}_scan_source", p.page_idx),
                        BBox::new(0., 0., p.width, p.height),
                        crate::schema::block_type::BlockType::Image,
                        format!("assets/p{}_scan.png", p.page_idx + 1),
                        vec![],
                    ));
                }
                pages.push(Page::new(p.page_idx, p.width, p.height, blocks));
            }
        }

        Ok(Document::new("extracted_document".to_string(), pages))
    }
}

impl DocumentBuilder for TextDocumentBuilder {
    fn build(&self, provider: &dyn DocumentProvider, ctx: &PipelineContext) -> Result<Document> {
        self.build_with_progress(provider, ctx, None, |_, _| {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PipelineConfig;
    use crate::context::ServiceRegistry;
    use crate::providers::traits::{LayoutProvider, LayoutService, OcrProvider, OcrService, PageImage};
    use crate::schema::bbox::BBox;
    use crate::schema::block::Block;
    use crate::schema::block_type::BlockType;
    use crate::schema::line::Line;
    use crate::schema::span::Span;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct HybridTestProvider {
        native_lines: Vec<Line>,
    }

    impl DocumentProvider for HybridTestProvider {
        fn page_count(&self) -> Result<usize> {
            Ok(1)
        }
        fn page_size(&self, _page_index: usize) -> Result<(f64, f64)> {
            Ok((600.0, 800.0))
        }
        fn render_page(&self, _page_index: usize, dpi: u32) -> Result<PageImage> {
            let w = ((600.0 * dpi as f64) / 72.0) as u32;
            let h = ((800.0 * dpi as f64) / 72.0) as u32;
            Ok(PageImage {
                width: w,
                height: h,
                bytes: vec![255u8; (w as usize) * (h as usize) * 4],
            })
        }
        fn extract_native_text(&self, _page_index: usize) -> Result<Vec<Line>> {
            Ok(self.native_lines.clone())
        }
    }

    #[test]
    fn partial_ocr_keeps_uncovered_native_lines_exactly_once() {
        let make_line = |text: &str, y: f64| {
            let bbox = BBox::new(30., y, 240., y + 12.);
            Line::new(vec![Span::new(text.into(), "Font".into(), 12., bbox, vec![])], bbox)
        };
        let mut native = vec![make_line("Title", 20.), make_line("Body", 60.)];
        TextDocumentBuilder::merge_full_ocr(&mut native, vec![make_line("Title", 21.)]);
        let texts: Vec<_> = native.iter().map(Line::text).collect();
        assert_eq!(texts, ["Body", "Title"]);
        TextDocumentBuilder::merge_full_ocr(&mut native, vec![make_line(" ", 60.)]);
        assert_eq!(native.len(), 2);
    }

    struct StubLayoutProvider;
    impl LayoutProvider for StubLayoutProvider {
        fn detect_layout(&self, _img: &[u8], width: u32, height: u32) -> Result<Vec<Block>> {
            // Return one covered Text block at top and one uncovered scanned Table block below
            let sx = width as f64 / 600.0;
            let sy = height as f64 / 800.0;
            Ok(vec![
                Block::new(
                    "l0".to_string(),
                    BBox::new(30.0 * sx, 30.0 * sy, 500.0 * sx, 100.0 * sy),
                    BlockType::Text,
                    String::new(),
                    vec![],
                )
                .with_confidence(0.95),
                Block::new(
                    "l1".to_string(),
                    BBox::new(30.0 * sx, 200.0 * sy, 500.0 * sx, 400.0 * sy),
                    BlockType::Table,
                    String::new(),
                    vec![],
                )
                .with_confidence(0.68)
                .with_needs_review(true),
            ])
        }
    }

    struct CountingOcrProvider {
        calls: Arc<AtomicUsize>,
    }
    impl OcrProvider for CountingOcrProvider {
        fn recognize_text(&self, _img: &[u8], width: u32, height: u32) -> Result<Vec<Line>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let bbox = BBox::new(10.0, 10.0, (width as f64 - 10.0).max(20.0), (height as f64 * 0.3).max(20.0));
            let span = Span::new(
                "| Col A | Col B |".to_string(),
                "OCR(conf=0.71)".to_string(),
                12.0,
                bbox,
                vec![],
            );
            Ok(vec![Line::new(vec![span], bbox)])
        }
    }

    #[test]
    fn test_hybrid_regional_crop_ocr_and_low_confidence_flag() {
        let native_bbox = BBox::new(40.0, 45.0, 450.0, 65.0);
        let native_line = Line::new(
            vec![Span::new(
                "Clean native paragraph text.".to_string(),
                "Helvetica".to_string(),
                12.0,
                native_bbox,
                vec![],
            )],
            native_bbox,
        );
        let provider = HybridTestProvider {
            native_lines: vec![native_line],
        };

        let ocr_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = ServiceRegistry::new();
        registry.register(Arc::new(LayoutService::new(Arc::new(StubLayoutProvider))));
        registry.register(Arc::new(OcrService::new(Arc::new(CountingOcrProvider {
            calls: ocr_calls.clone(),
        }))));

        let ctx = PipelineContext::new(PipelineConfig::default(), registry);
        let doc = TextDocumentBuilder.build(&provider, &ctx).expect("build ok");

        assert_eq!(ocr_calls.load(Ordering::SeqCst), 1);
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].blocks.len(), 2);
        assert_eq!(doc.pages[0].blocks[0].text, "Clean native paragraph text.");
        assert!(!doc.pages[0].blocks[0].needs_review);
        assert_eq!(doc.pages[0].blocks[1].block_type, BlockType::Table);
        assert_eq!(doc.pages[0].blocks[1].text, "| Col A | Col B |");
        assert!(doc.pages[0].blocks[1].needs_review);
    }
}
