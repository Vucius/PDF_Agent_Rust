use crate::builders::document_builder::TextDocumentBuilder;
use crate::context::pipeline_context::PipelineContext;
use crate::error::{Error, Result};
use crate::pipeline::cancel_token::CancelToken;
use crate::pipeline::job_event::{JobEvent, JobProgress};
use crate::pipeline::stage::PipelineStage;
use crate::processors::block_relabel_processor::BlockRelabelProcessor;
use crate::processors::debug_processor::DebugProcessor;
use crate::processors::equation_processor::EquationProcessor;
use crate::processors::heading_processor::HeadingProcessor;
use crate::processors::line_merge_processor::LineMergeProcessor;
use crate::processors::list_processor::ListProcessor;
use crate::processors::llm_simple_meta_processor::LlmSimpleMetaProcessor;
use crate::processors::order_processor::OrderProcessor;
use crate::processors::table_merge_processor::TableMergeProcessor;
use crate::processors::table_processor::TableProcessor;
use crate::processors::toc_processor::TocProcessor;
use crate::processors::traits::DocumentProcessor;
use crate::providers::traits::DocumentProvider;
use crate::renderers::html_renderer::HtmlRenderer;
use crate::renderers::json_renderer::JsonRenderer;
use crate::renderers::markdown_renderer::MarkdownRenderer;
use crate::renderers::traits::DocumentRenderer;
use tokio::sync::mpsc::UnboundedSender;

pub struct PdfConverter {
    processors: Vec<Box<dyn DocumentProcessor>>,
}

impl PdfConverter {
    pub fn new() -> Self {
        Self {
            processors: vec![
                Box::new(DebugProcessor),
                Box::new(OrderProcessor),
                Box::new(BlockRelabelProcessor),
                Box::new(TableProcessor),
                Box::new(TableMergeProcessor),
                Box::new(HeadingProcessor),
                Box::new(TocProcessor),
                Box::new(EquationProcessor),
                Box::new(ListProcessor),
                Box::new(LineMergeProcessor),
                Box::new(LlmSimpleMetaProcessor),
            ],
        }
    }

    fn ensure_content(document: &crate::schema::document::Document) -> Result<()> {
        if document
            .pages
            .iter()
            .flat_map(|p| &p.blocks)
            .any(|b| !b.is_scan_source() && !b.text.trim().is_empty())
        {
            return Ok(());
        }
        Err(Error::Inference(
            "No content extracted from selected pages. Check page range, PDFium and OCR models.".into(),
        ))
    }

    /// Local-only conversion. VLM modes must use the asynchronous entry point.
    pub fn convert_sync(
        &self,
        job_id: &str,
        provider: &dyn DocumentProvider,
        ctx: &PipelineContext,
        cancel_token: &CancelToken,
        event_sender: Option<UnboundedSender<JobEvent>>,
    ) -> Result<(String, crate::schema::document::Document)> {
        let mode = ctx.config.ocr_mode.trim().to_ascii_lowercase();
        if matches!(mode.as_str(), "vlm" | "auto+vlm") {
            return Err(Error::Llm("VLM mode requires asynchronous conversion".into()));
        }
        self.convert_local(job_id, provider, ctx, cancel_token, event_sender)
    }

    pub(crate) fn convert_local(
        &self,
        job_id: &str,
        provider: &dyn DocumentProvider,
        ctx: &PipelineContext,
        cancel_token: &CancelToken,
        event_sender: Option<UnboundedSender<JobEvent>>,
    ) -> Result<(String, crate::schema::document::Document)> {
        let start_time = std::time::Instant::now();
        let total_pages = provider.page_count()?;

        let send_progress = |stage: PipelineStage, current_page: usize| {
            if let Some(ref sender) = event_sender {
                let progress = JobProgress {
                    job_id: job_id.to_string(),
                    stage,
                    current_page,
                    total_pages,
                    elapsed_seconds: start_time.elapsed().as_secs_f32(),
                };
                let _ = sender.send(JobEvent::Progress(progress));
            }
        };

        if cancel_token.is_cancelled() {
            return Err(Error::Cancelled);
        }

        // 1. Loading PDF, Layout Analysis, and Hybrid Native/OCR Extraction with per-page progress
        send_progress(PipelineStage::LoadingPdf, 0);
        let mode = ctx.config.ocr_mode.trim().to_ascii_lowercase();
        let scans = super::deskew::ScanView::new(provider);
        let provider: &dyn DocumentProvider = if matches!(mode.as_str(), "never" | "vlm") {
            provider
        } else {
            &scans
        };
        let builder = TextDocumentBuilder;
        let mut document =
            builder.build_with_progress(provider, ctx, Some(cancel_token), |stage, page_num| {
                send_progress(stage, page_num);
            })?;

        if cancel_token.is_cancelled() {
            return Err(Error::Cancelled);
        }

        // 2. Running Processors
        send_progress(PipelineStage::RunningProcessors, total_pages);
        for processor in &self.processors {
            if cancel_token.is_cancelled() {
                return Err(Error::Cancelled);
            }
            processor.process(&mut document, ctx)?;
        }

        if !matches!(mode.as_str(), "never" | "vlm") {
            super::formula_ocr::recognize_scans(&mut document, provider, ctx, cancel_token)?;
        }

        scans.restore(&mut document);

        // 3. Rendering according to configured output_format ("markdown" | "json" | "html")
        send_progress(PipelineStage::Rendering, total_pages);
        if cancel_token.is_cancelled() {
            return Err(Error::Cancelled);
        }

        if !matches!(mode.as_str(), "vlm" | "auto+vlm") {
            Self::ensure_content(&document)?;
        }
        let output = self.render_output(&document, ctx)?;
        Ok((output, document))
    }

    pub fn render_output(
        &self,
        document: &crate::schema::document::Document,
        ctx: &PipelineContext,
    ) -> Result<String> {
        match ctx.config.output_format.trim().to_ascii_lowercase().as_str() {
            "json" => {
                let val = JsonRenderer.render(document, ctx)?;
                Ok(serde_json::to_string_pretty(&val)?)
            }
            "html" => HtmlRenderer.render(document, ctx),
            _ => MarkdownRenderer.render(document, ctx),
        }
    }

    /// Optional async VLM page parsing / hard-page refinement using the configured multimodal
    /// `LlmService` (e.g., local Ollama vision models such as `qwen2.5vl` / `minicpm-v`).
    /// Active when `ocr_mode == "vlm"` (all pages) or `ocr_mode == "auto+vlm"` (only low-confidence
    /// or empty pages).
    #[allow(clippy::too_many_arguments)]
    pub async fn refine_with_vlm(
        &self,
        job_id: &str,
        provider: &dyn DocumentProvider,
        ctx: &PipelineContext,
        cancel_token: &CancelToken,
        event_sender: Option<UnboundedSender<JobEvent>>,
        document: &mut crate::schema::document::Document,
        start_time: std::time::Instant,
    ) -> Result<bool> {
        let mode = ctx.config.ocr_mode.trim().to_ascii_lowercase();
        if mode != "vlm" && mode != "auto+vlm" {
            return Ok(false);
        }
        let unavailable = || {
            if mode == "vlm" {
                return Err(Error::Llm("VLM mode requires a configured vision provider".into()));
            }
            Self::ensure_content(document)?;
            Ok(false)
        };
        if ctx.config.llm.provider.trim().eq_ignore_ascii_case("mock") {
            return unavailable();
        }
        let Some(llm_wrapper) = ctx.registry.get::<crate::providers::traits::LlmServiceWrapper>() else {
            return unavailable();
        };

        let total_pages = provider.page_count().unwrap_or(document.pages.len());
        let dpi = ctx.config.models.dpi_ocr.clamp(120, 192);
        let mut modified = false;

        for page in &mut document.pages {
            if cancel_token.is_cancelled() {
                return Err(Error::Cancelled);
            }

            let needs_vlm = if mode == "vlm" {
                true
            } else {
                let total_blocks = page.blocks.iter().filter(|b| !b.is_scan_source()).count();
                let review_blocks = page.blocks.iter().filter(|b| b.needs_review).count();
                let has_text = page
                    .blocks
                    .iter()
                    .any(|b| !b.is_scan_source() && !b.text.trim().is_empty());
                !has_text || (total_blocks > 0 && review_blocks * 2 >= total_blocks)
            };

            if !needs_vlm {
                continue;
            }

            if let Some(ref sender) = event_sender {
                let _ = sender.send(JobEvent::Progress(JobProgress {
                    job_id: job_id.to_string(),
                    stage: PipelineStage::Ocr,
                    current_page: page.index + 1,
                    total_pages,
                    elapsed_seconds: start_time.elapsed().as_secs_f32(),
                }));
            }

            let png_bytes = match provider.render_page_png(page.index, dpi) {
                Ok(bytes) => bytes,
                Err(e) if mode == "vlm" => return Err(Error::Pdf(format!("Page {}: {e}", page.index + 1))),
                Err(_) => continue,
            };
            let b64 = encode_base64_rfc4648(&png_bytes);
            let req = crate::providers::traits::LlmRequest {
                system_prompt: Some(
                    "You are a precise PDF-to-Markdown document parser. Transcribe the page faithfully into clean GitHub-Flavored Markdown (headings with #, tables with |---|, display math with $$...$$, bullet lists with - ). Preserve original language. Output ONLY the Markdown content with no commentary."
                        .to_string(),
                ),
                user_prompt: "Convert this PDF page image into clean structured Markdown."
                    .to_string(),
                temperature: Some(0.1),
                max_tokens: Some(4096),
                json_mode: false,
                images: vec![crate::providers::traits::LlmImage {
                    mime_type: "image/png".to_string(),
                    data_base64: b64,
                }],
            };

            let reply = match llm_wrapper.service.complete(req).await {
                Ok(reply) => reply,
                Err(e) if mode == "vlm" => return Err(Error::Llm(format!("Page {}: {e}", page.index + 1))),
                Err(_) => continue,
            };
            let parsed = parse_vlm_markdown_to_blocks(page.index, page.width, page.height, &reply);
            if !parsed.iter().any(|b| !b.text.trim().is_empty()) {
                if mode == "vlm" {
                    return Err(Error::Llm(format!("No VLM content for page {}", page.index + 1)));
                }
                continue;
            }
            // A page transcription cannot replace source images or audit crops.
            let mut replacement = parsed;
            replacement.extend(
                std::mem::take(&mut page.blocks)
                    .into_iter()
                    .filter(|b| b.block_type == crate::schema::block_type::BlockType::Image
                        || b.id.ends_with("_latex")),
            );
            page.blocks = replacement;
            modified = true;
        }

        Self::ensure_content(document)?;
        Ok(modified)
    }

    pub async fn convert(
        &self,
        job_id: &str,
        provider: &dyn DocumentProvider,
        ctx: &PipelineContext,
        cancel_token: &CancelToken,
        event_sender: Option<UnboundedSender<JobEvent>>,
    ) -> Result<(String, crate::schema::document::Document)> {
        let start_time = std::time::Instant::now();
        let (mut output, mut document) =
            self.convert_local(job_id, provider, ctx, cancel_token, event_sender.clone())?;
        if self
            .refine_with_vlm(
                job_id,
                provider,
                ctx,
                cancel_token,
                event_sender,
                &mut document,
                start_time,
            )
            .await?
        {
            output = self.render_output(&document, ctx)?;
        }
        Ok((output, document))
    }
}

fn parse_vlm_markdown_to_blocks(
    page_idx: usize,
    page_w: f64,
    page_h: f64,
    markdown: &str,
) -> Vec<crate::schema::block::Block> {
    use crate::schema::{bbox::BBox, block::Block, block_type::BlockType};

    // Strip outer ```markdown fences if model wrapped output
    let cleaned = markdown.trim();
    let body = if cleaned.starts_with("```") {
        let lines: Vec<&str> = cleaned.lines().collect();
        let start = 1.min(lines.len());
        let end = if lines.last().is_some_and(|l| l.trim() == "```") {
            lines.len().saturating_sub(1).max(start)
        } else {
            lines.len()
        };
        lines.get(start..end).unwrap_or(&[]).join("\n")
    } else {
        cleaned.to_string()
    };

    let chunks: Vec<&str> = body
        .split("\n\n")
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .collect();
    let count = chunks.len().max(1);
    let step_h = ((page_h - 60.0).max(40.0)) / (count as f64);

    let mut blocks = Vec::with_capacity(chunks.len());
    for (idx, chunk) in chunks.into_iter().enumerate() {
        let (btype, text) = if let Some(rest) = chunk.strip_prefix("# ") {
            (BlockType::Heading1, rest.trim().to_string())
        } else if let Some(rest) = chunk.strip_prefix("## ") {
            (BlockType::Heading2, rest.trim().to_string())
        } else if let Some(rest) = chunk.strip_prefix("### ") {
            (BlockType::Heading3, rest.trim().to_string())
        } else if chunk.starts_with('|') && chunk.contains("---") {
            (BlockType::Table, chunk.to_string())
        } else if chunk.starts_with("$$") && chunk.ends_with("$$") {
            let inner = chunk
                .trim_start_matches("$$")
                .trim_end_matches("$$")
                .trim()
                .to_string();
            (BlockType::Equation, inner)
        } else if let Some(rest) = chunk
            .strip_prefix("- ")
            .or_else(|| chunk.strip_prefix("* "))
        {
            (BlockType::ListItem, rest.trim().to_string())
        } else {
            (BlockType::Text, chunk.to_string())
        };

        let y0 = (30.0 + (idx as f64) * step_h).min(page_h - 10.0).max(0.0);
        let y1 = (y0 + step_h * 0.85).min(page_h);
        blocks.push(
            Block::new(
                format!("p{}_vlm_{}", page_idx, idx),
                BBox::new(30.0, y0, (page_w - 30.0).max(60.0), y1),
                btype,
                text,
                vec![],
            )
            .with_confidence(0.92),
        );
    }
    blocks
}

fn encode_base64_rfc4648(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk.first().copied().unwrap_or(0) as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

impl Default for PdfConverter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::ServiceRegistry;
    use crate::providers::traits::{LlmRequest, LlmService, LlmServiceWrapper, PageImage};
    use crate::schema::line::Line;
    use std::sync::Arc;

    struct DummyPngProvider;
    impl DocumentProvider for DummyPngProvider {
        fn page_count(&self) -> Result<usize> {
            Ok(1)
        }
        fn page_content_summary(
            &self,
            _: usize,
        ) -> Option<crate::providers::traits::PageContentSummary> {
            Some(crate::providers::traits::PageContentSummary {
                large_image_objects: 1,
                image_objects: 1,
                path_objects: 0,
                form_objects: 0,
            })
        }
        fn page_size(&self, _page_index: usize) -> Result<(f64, f64)> {
            Ok((600.0, 800.0))
        }
        fn render_page(&self, _page_index: usize, _dpi: u32) -> Result<PageImage> {
            Ok(PageImage {
                width: 4,
                height: 4,
                bytes: vec![255; 64],
            })
        }
        fn render_page_png(&self, _page_index: usize, _dpi: u32) -> Result<Vec<u8>> {
            Ok(vec![137, 80, 78, 71])
        }
        fn extract_native_text(&self, _page_index: usize) -> Result<Vec<Line>> {
            Ok(vec![])
        }
    }

    #[tokio::test]
    async fn empty_extraction_cannot_report_success() {
        for mode in ["auto", "vlm", "auto+vlm"] {
            let cfg = crate::config::PipelineConfig {
                ocr_mode: mode.into(),
                ..Default::default()
            };
            let ctx = PipelineContext::new(cfg, ServiceRegistry::new());
            let result = PdfConverter::new()
                .convert("empty", &DummyPngProvider, &ctx, &CancelToken::new(), None)
                .await;
            assert!(result.is_err(), "empty conversion succeeded for {mode}");
        }
    }

    struct StubVlmService;
    #[async_trait::async_trait]
    impl LlmService for StubVlmService {
        async fn complete(&self, request: LlmRequest) -> Result<String> {
            assert_eq!(request.images.len(), 1);
            assert_eq!(request.images[0].data_base64, "iVBORw==");
            Ok("```markdown\n# Scanned Report\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n$$E = mc^2$$\n```".to_string())
        }
        async fn complete_json(&self, _request: LlmRequest) -> Result<serde_json::Value> {
            Ok(serde_json::json!({}))
        }
    }

    #[tokio::test]
    async fn automatic_vision_retains_source_link_after_replacing_scan_text() {
        let mut cfg = crate::config::PipelineConfig {
            ocr_mode: "auto+vlm".into(),
            ..Default::default()
        };
        cfg.llm.provider = "ollama".into();
        let mut registry = ServiceRegistry::new();
        registry.register(Arc::new(LlmServiceWrapper::new(Arc::new(StubVlmService))));
        let ctx = PipelineContext::new(cfg, registry);
        let (md, _) = PdfConverter::new()
            .convert("scan", &DummyPngProvider, &ctx, &CancelToken::new(), None)
            .await
            .unwrap();
        assert!(md.contains("E = mc^2"));
        assert_eq!(
            md.matches("[Original scan, page 1](assets/p1_scan.png)")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn test_vlm_ocr_mode_parses_markdown_blocks() {
        let mut cfg = crate::config::PipelineConfig {
            ocr_mode: "vlm".to_string(),
            ..Default::default()
        };
        cfg.llm.provider = "ollama".to_string();
        cfg.llm.model_name = "qwen2.5vl:7b".to_string();

        let mut registry = ServiceRegistry::new();
        registry.register(Arc::new(LlmServiceWrapper::new(Arc::new(StubVlmService))));
        let ctx = PipelineContext::new(cfg, registry);

        let (md, doc) = PdfConverter::new()
            .convert("vlm_job", &DummyPngProvider, &ctx, &CancelToken::new(), None)
            .await
            .expect("vlm convert ok");

        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].blocks.len(), 3);
        assert!(md.contains("# Scanned Report"));
        assert!(md.contains("| A | B |"));
        assert!(md.contains("E = mc^2"));
    }
}
