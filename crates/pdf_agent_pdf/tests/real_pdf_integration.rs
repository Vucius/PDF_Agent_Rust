use pdf_agent_core::builders::quality_checker::QualityChecker;
use pdf_agent_core::config::PipelineConfig;
use pdf_agent_core::context::{PipelineContext, ServiceRegistry};
use pdf_agent_core::pipeline::cancel_token::CancelToken;
use pdf_agent_core::pipeline::converter::PdfConverter;
use pdf_agent_core::providers::traits::DocumentProvider;
use pdf_agent_core::schema::{bbox::BBox, block::Block, block_type::BlockType, document::Document, page::Page};
use pdf_agent_pdf::{export_document_images, is_pdfium_available, PdfProvider};
use std::path::PathBuf;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

/// Returns `true` if PDFium is available; panics when `PDF_AGENT_REQUIRE_PDFIUM=1` (used in CI)
/// so CI never silently skips real PDFium integration tests.
fn require_pdfium_or_skip() -> bool {
    if is_pdfium_available() {
        return true;
    }
    if std::env::var("PDF_AGENT_REQUIRE_PDFIUM")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        panic!("PDF_AGENT_REQUIRE_PDFIUM=1 is set, but libpdfium could not be loaded!");
    }
    eprintln!("Skipping PDFium-only assertion (libpdfium not installed locally)");
    false
}

#[test]
fn test_digital_article_fast_path_and_text() {
    if !require_pdfium_or_skip() {
        return;
    }

    let path = fixture_path("digital_article.pdf");
    let provider = PdfProvider::open(&path).expect("open digital_article.pdf");
    assert_eq!(provider.page_count().expect("page count"), 2);

    // Page 0 must satisfy the object-precheck fast-path (zero large images, clean native text)
    let summary = provider
        .page_content_summary(0)
        .expect("PDFium page content summary");
    assert_eq!(summary.large_image_objects, 0);
    let native_p0 = provider.extract_native_text(0).expect("extract p0");
    assert!(
        QualityChecker::can_skip_layout_fast_path(&native_p0, &summary),
        "Clean digital article page should qualify for fast-path: summary={:?}, lines={}",
        summary,
        native_p0.len()
    );

    // Full converter produces clean Markdown for both pages
    let ctx = PipelineContext::new(PipelineConfig::default(), ServiceRegistry::new());
    let (md, doc) = PdfConverter::new()
        .convert_sync("l2_digital", &provider, &ctx, &CancelToken::new(), None)
        .expect("convert digital_article");

    assert_eq!(doc.pages.len(), 2);
    assert!(md.contains("PDF Agent Rust Technical Specification"));
    assert!(md.contains("Architecture Overview"));
    assert!(md.contains("DIGITAL_PAGE_TWO_OK"));
    assert!(md.contains("<!-- Page 2 -->"));
}

#[test]
fn test_two_col_and_table_reading_order_and_gfm_table() {
    if !require_pdfium_or_skip() {
        return;
    }

    let path = fixture_path("two_col_and_table.pdf");
    let provider = PdfProvider::open(&path).expect("open two_col_and_table.pdf");
    assert_eq!(provider.page_count().expect("page count"), 1);

    let ctx = PipelineContext::new(PipelineConfig::default(), ServiceRegistry::new());
    let (md, _doc) = PdfConverter::new()
        .convert_sync("l2_two_col", &provider, &ctx, &CancelToken::new(), None)
        .expect("convert two_col_and_table");

    // Verify strict two-column XY-Cut reading order: left column must precede right column
    let pos_left_1 = md
        .find("LEFT_COL_FIRST_SENTENCE")
        .expect("left col sentence 1");
    let pos_left_2 = md
        .find("LEFT_COL_SECOND_SENTENCE")
        .expect("left col sentence 2");
    let pos_right_1 = md
        .find("RIGHT_COL_FIRST_SENTENCE")
        .expect("right col sentence 1");
    let pos_right_2 = md
        .find("RIGHT_COL_SECOND_SENTENCE")
        .expect("right col sentence 2");

    assert!(pos_left_1 < pos_left_2, "left column internal order:\n{}", md);
    assert!(pos_left_2 < pos_right_1, "left col must precede right col:\n{}", md);
    assert!(pos_right_1 < pos_right_2, "right column internal order:\n{}", md);

    // Verify 3-column GFM table reconstruction
    assert!(md.contains("| --- | --- | --- |"), "expected 3-col GFM separator:\n{}", md);
    assert!(md.contains("NativeText"));
    assert!(md.contains("PDFium"));
    assert!(md.contains("LayoutOCR"));
}

#[test]
fn test_embedded_figure_detects_large_image_and_exports_png() {
    if !require_pdfium_or_skip() {
        return;
    }

    let path = fixture_path("embedded_figure.pdf");
    let provider = PdfProvider::open(&path).expect("open embedded_figure.pdf");
    let summary = provider
        .page_content_summary(0)
        .expect("PDFium page content summary");
    assert!(
        summary.large_image_objects >= 1,
        "Expected embedded large raster image, got {:?}",
        summary
    );

    let native = provider.extract_native_text(0).expect("extract native");
    assert!(
        !QualityChecker::can_skip_layout_fast_path(&native, &summary),
        "Pages with large embedded images MUST NOT skip layout detection"
    );

    // Exercise real PNG figure cropping via `export_document_images` into isolated temp dir
    let out_dir = std::env::temp_dir().join(format!("pdf_agent_l2_fig_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).expect("create temp dir");

    let img_block = Block::new(
        "p0_fig1".to_string(),
        BBox::new(80.0, 180.0, 300.0, 322.0),
        BlockType::Image,
        "assets/p0_fig1.png".to_string(),
        vec![],
    );
    let doc = Document::new(
        "embedded_figure.pdf".to_string(),
        vec![Page::new(0, 612.0, 792.0, vec![img_block])],
    );

    let exported = export_document_images(&provider, &doc, &out_dir, 144).expect("export png");
    assert_eq!(exported, 1);

    let png_path = out_dir.join("assets").join("p0_fig1.png");
    let png_bytes = std::fs::read(&png_path).expect("read exported png");
    assert!(png_bytes.len() > 256, "PNG too small: {}", png_bytes.len());
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n", "Invalid PNG signature");

    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn test_encrypted_pdf_rejects_missing_or_wrong_password_and_unlocks() {
    if !require_pdfium_or_skip() {
        return;
    }

    let path = fixture_path("encrypted_test1234.pdf");

    // 1. Opening without password must fail with a password error
    let err_no_pw = PdfProvider::open(&path)
        .err()
        .expect("encrypted PDF without password must fail");
    assert!(
        err_no_pw.to_string().to_ascii_lowercase().contains("password"),
        "unexpected error: {}",
        err_no_pw
    );

    // 2. Wrong password must fail
    let err_wrong = PdfProvider::open_with_password(&path, Some("wrong_pw"))
        .err()
        .expect("encrypted PDF with wrong password must fail");
    assert!(
        err_wrong.to_string().to_ascii_lowercase().contains("password"),
        "unexpected error: {}",
        err_wrong
    );

    // 3. Correct password unlocks and extracts text cleanly
    let provider =
        PdfProvider::open_with_password(&path, Some("test1234")).expect("unlock with test1234");
    assert_eq!(provider.page_count().expect("page count"), 1);
    let lines = provider.extract_native_text(0).expect("extract unlocked text");
    let joined: String = lines.iter().map(|l| l.text()).collect::<Vec<_>>().join("\n");
    assert!(
        joined.contains("SECRET_UNLOCK_VERIFIED_1234"),
        "Unlocked text mismatch: {}",
        joined
    );
}

#[test]
fn math_fixtures_have_no_native_text_layer() -> Result<(), Box<dyn std::error::Error>> {
    if !require_pdfium_or_skip() {
        return Ok(());
    }
    for (name, pages) in [
        ("scanned_equation.pdf", 1),
        ("scanned_calculus.pdf", 2),
        ("scanned_skew.pdf", 3),
        ("scanned_mixed.pdf", 1),
        ("scanned_faint.pdf", 1),
        ("scanned_inline.pdf", 1),
        ("scanned_low_res.pdf", 1),
    ] {
        let provider = PdfProvider::open(fixture_path(name))?;
        assert_eq!(provider.page_count()?, pages);
        for index in 0..pages {
            assert!(provider.extract_native_text(index)?.is_empty(), "{name} page {index}");
            assert!(provider.page_content_summary(index).is_some_and(|s| s.large_image_objects > 0));
        }
    }
    Ok(())
}

#[test]
fn test_scanned_image_only_triggers_full_page_ocr_degrade() {
    if !require_pdfium_or_skip() {
        return;
    }

    let path = fixture_path("scanned_image_only.pdf");
    let provider = PdfProvider::open(&path).expect("open scanned_image_only.pdf");

    let summary = provider
        .page_content_summary(0)
        .expect("PDFium page content summary");
    assert!(summary.large_image_objects >= 1);

    let native = provider.extract_native_text(0).expect("extract native");
    assert!(native.is_empty(), "scanned image-only page should have 0 native lines");

    let report = QualityChecker::assess_page(&native, &[]);
    assert!(report.degrade_full_page);

    // Verify rendering to PNG bytes succeeds for multimodal VLM / OCR pipelines
    let png = provider.render_page_png(0, 96).expect("render_page_png ok");
    assert!(png.len() > 512);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
}
