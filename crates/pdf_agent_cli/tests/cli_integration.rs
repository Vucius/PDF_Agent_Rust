use std::path::PathBuf;
use std::process::Command;

fn cli_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdf_agent_cli"))
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("pdf_agent_pdf")
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn require_pdfium_or_skip() -> bool {
    if pdf_agent_pdf::is_pdfium_available() {
        return true;
    }
    if std::env::var("PDF_AGENT_REQUIRE_PDFIUM")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        panic!("PDF_AGENT_REQUIRE_PDFIUM=1 is set, but libpdfium could not be loaded!");
    }
    false
}

#[test]
fn empty_scan_and_unconfigured_vlm_do_not_write_success_files() {
    for (input, mode) in [("scanned_image_only.pdf", "never"), ("digital_article.pdf", "vlm")] {
        let dir = std::env::temp_dir().join(format!("pdf_agent_empty_{}_{}", std::process::id(), mode));
        std::fs::create_dir(&dir).expect("fresh isolated test directory");
        let dest = dir.join("out.md");
        let result = Command::new(cli_bin())
            .current_dir(&dir)
            .env("PDF_AGENT_MODELS_DIR", &dir)
            .arg("--input").arg(fixture_path(input))
            .arg("--output").arg(&dest)
            .args(["--ocr-mode", mode, "--llm-provider", "mock"])
            .output().expect("run CLI");
        assert!(!result.status.success(), "unexpected success for {mode}");
        assert!(!dest.exists());
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(message.contains(if mode == "vlm" { "vision provider" } else { "No content extracted" }), "{message}");
        std::fs::remove_dir(&dir).expect("empty test directory");
    }
}

#[test]
fn test_cli_help_lists_core_flags() {
    let output = Command::new(cli_bin())
        .arg("--help")
        .output()
        .expect("run pdf_agent_cli --help");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("PDF_Agent_Rust CLI"));
    assert!(stdout.contains("--ocr-mode"));
    assert!(stdout.contains("--format"));
    assert!(stdout.contains("--password"));
    assert!(stdout.contains("--llm-provider"));
}

#[test]
fn test_cli_converts_digital_pdf_to_markdown_html_and_json() {
    if !require_pdfium_or_skip() {
        return;
    }

    let tmp_dir = std::env::temp_dir().join(format!("pdf_agent_cli_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

    let pdf = fixture_path("digital_article.pdf");

    // 1. Markdown output
    let md_out = tmp_dir.join("out.md");
    let st_md = Command::new(cli_bin())
        .args(["--input", pdf.to_str().unwrap(), "--output", md_out.to_str().unwrap(), "--ocr-mode", "auto", "--format", "markdown"])
        .output()
        .expect("run cli markdown");
    assert!(
        st_md.status.success(),
        "CLI markdown failed: {}",
        String::from_utf8_lossy(&st_md.stderr)
    );
    let md_text = std::fs::read_to_string(&md_out).expect("read out.md");
    assert!(md_text.contains("PDF Agent Rust Technical Specification"));
    assert!(md_text.contains("DIGITAL_PAGE_TWO_OK"));

    // 2. HTML output
    let html_out = tmp_dir.join("out.html");
    let st_html = Command::new(cli_bin())
        .args(["--input", pdf.to_str().unwrap(), "--output", html_out.to_str().unwrap(), "--ocr-mode", "auto", "--format", "html"])
        .output()
        .expect("run cli html");
    assert!(st_html.status.success());
    let html_text = std::fs::read_to_string(&html_out).expect("read out.html");
    assert!(html_text.contains("<!DOCTYPE html>"));
    assert!(html_text.contains("DIGITAL_PAGE_TWO_OK"));

    // 3. JSON output
    let json_out = tmp_dir.join("out.json");
    let st_json = Command::new(cli_bin())
        .args(["--input", pdf.to_str().unwrap(), "--output", json_out.to_str().unwrap(), "--ocr-mode", "auto", "--format", "json"])
        .output()
        .expect("run cli json");
    assert!(st_json.status.success());
    let json_text = std::fs::read_to_string(&json_out).expect("read out.json");
    assert!(json_text.trim_start().starts_with('{'));
    assert!(json_text.contains("\"pages\""));
    assert!(json_text.contains("DIGITAL_PAGE_TWO_OK"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_cli_encrypted_pdf_requires_and_accepts_password() {
    if !require_pdfium_or_skip() {
        return;
    }

    let tmp_dir = std::env::temp_dir().join(format!("pdf_agent_cli_enc_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

    let pdf = fixture_path("encrypted_test1234.pdf");
    let out_md = tmp_dir.join("unlocked.md");

    // Without password -> non-zero exit
    let fail_res = Command::new(cli_bin())
        .args(["--input", pdf.to_str().unwrap(), "--output", out_md.to_str().unwrap()])
        .output()
        .expect("run cli without password");
    assert!(!fail_res.status.success(), "Encrypted PDF without --password must fail");

    // With correct password -> succeeds and extracts secret text
    let ok_res = Command::new(cli_bin())
        .args([
            "--input",
            pdf.to_str().unwrap(),
            "--output",
            out_md.to_str().unwrap(),
            "--password",
            "test1234",
        ])
        .output()
        .expect("run cli with password");
    assert!(
        ok_res.status.success(),
        "CLI with --password failed: {}",
        String::from_utf8_lossy(&ok_res.stderr)
    );
    let md = std::fs::read_to_string(&out_md).expect("read unlocked.md");
    assert!(md.contains("SECRET_UNLOCK_VERIFIED_1234"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
