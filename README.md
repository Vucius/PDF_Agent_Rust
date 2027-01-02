# PDF_Agent_Rust

A high-performance, zero-Python cross-platform desktop **PDF → Markdown / JSON / HTML conversion & human-in-the-loop proofreading workbench** written in Rust. Built on a layered pipeline inspired by [Marker](https://github.com/VikParuchuri/marker) with an `iced 0.12` native desktop UI, it pairs native PDF extraction (PDFium C++ primary + `lopdf` fallback) with lightweight **Apache 2.0** ONNX models (`PP-DocLayout-S` + `PP-OCRv5_mobile`) local Pix2Text-MFR formula recognition and optional local block-level multimodal LLM patching.

## Features

- **Hybrid Native + Regional OCR Pipeline** — Extracts native text with full CIDFont / ToUnicode CMap / CJK support via PDFium C++ (`lopdf` fallback) and normalizes Kangxi & CJK Radicals Supplement glyphs; a 3-gate `QualityChecker` (PUA/garbled ratio, line overlap, 96-DPI layout coverage) triggers full-page or **regional 192-DPI crop OCR** only where needed.
- **Encrypted PDF Support** — Opens password-protected RC4/AES-128/AES-256 PDFs natively via PDFium (`--password` in CLI, in-memory password unlock prompt in the desktop app; passwords are never persisted to disk).
- **Lightweight Apache 2.0 ONNX Base (~25.1 MB) + One-Click Downloader** — Auto-discovers `PP-DocLayout-S` (4.69 MB FP32 PicoDet-S, also compatible with `PP-DocLayout-M`/`L`), `PP-OCRv5_mobile_det` (4.60 MB DBNet), `PP-OCRv5_mobile_rec` (15.77 MB SVTR CTC), and 18,383-token CJK+EN dictionary with staggered session unloading (`lazy_unload_ocr`). Includes a built-in **Settings → Download / Verify OCR + Math Models** button with pure-Rust FIPS 180-4 SHA-256 verification, atomic `.part` writes, and optional `HF_ENDPOINT` mirror support.
- **11 Modular AST Processors + Real Figure Export** — Column-first recursive XY-Cut reading order (`OrderProcessor`), GFM table reconstruction (`TableProcessor`), cross-page table merging with continuation-header deduplication (`TableMergeProcessor`), repeating header/footer & page-number removal (`BlockRelabelProcessor`), structural document metadata stats (`LlmSimpleMetaProcessor`), relative font-size heading detection, equation unwrapping, multi-bullet list splitting, CJK/de-hyphenated line merge, and **automatic PNG cropping of detected `BlockType::Image` figures into `assets/`** alongside exported Markdown / HTML.
- **Synchronized Dual-Pane Workbench** — Drag-and-drop PDF loading, multi-file **Batch PDFs** queue, **Recent Conversion History** reload, bidirectional PDF ↔ Markdown proportional scroll sync, `50%–250%` PDF zoom controls, page vs. full-doc Markdown scope toggle, live PDF bounding-box highlights (amber for `needs_review`, blue for selected block), one-click "Jump to Next Review Block", collapsible Activity Log panel, token cost estimate badge, window size persistence, and global shortcuts (`Cmd/Ctrl + O/S/Z/Y/+/-/0`).
- **3-Tier Local Block Correction Loop**:
  1. **Tier-1 Direct Manual Edit** — Zero-latency, zero-cost multiline in-place block editing (`text_editor`) with Undo/Redo.
  2. **Tier-2 Local 192-DPI Re-OCR** — Offline, zero-token single-block crop re-recognition feeding directly into red-green Diff preview.
  3. **Tier-3 Multimodal LLM Patch** — Crops the selected block at 192 DPI with neighboring text context and sends to OpenAI, Gemini, Anthropic, or Ollama with `TokenBucket` rate-limiting, exponential backoff retry (408/429/5xx), daily token quota enforcement, and line-level red-green Diff (`similar`) + 20-step Undo/Redo history.
- **Export Formats & OS-Standard Persistence** — One-click **Export MD / Export HTML / Export JSON** (HTML renderer emits semantic `<table><thead>/<tbody>`, grouped `<ul>`, and `<figure><img src="...">`). Settings, quotas, window size, and conversion history persist in OS application data directory (`SQLite`), while API keys are stored exclusively in the native OS keyring (macOS Keychain / Windows Credential Manager).

## Architecture

The project uses a **Cargo Workspace** with 7 crates following a strict dependency hierarchy:

```text
pdf_agent_app       — iced 0.12 desktop GUI shell (dual-pane sync, 3-tier repair, batch queue, model downloader)
pdf_agent_core      — Core document AST, 3-gate quality checker, 11 processors, MD/JSON/HTML renderers
pdf_agent_pdf       — PDFium C++ primary + lopdf fallback, password decryption, LRU PageCache, PNG figure export
pdf_agent_inference — Local ONNX Runtime inference (PP-DocLayout-S/M/L, DBNet, PP-OCRv5 CTC, NMS/unclip postprocess)
pdf_agent_llm       — Multimodal LLM adapters (OpenAI, Gemini, Anthropic, Ollama, Mock) + TokenBucket + Retry
pdf_agent_storage   — SQLite persistence (settings, jobs, documents, quotas) + OS Keyring + SQL migrations
pdf_agent_cli       — Command-line batch & diagnostic conversion tool
```

**Core Design Principle**: *"PDF conversion engine + desktop shell"*, not *"desktop project with PDF features"*.

## Prebuilt Packages & CI/CD

GitHub Actions continuously validates and packages **macOS (`arm64`)** and **Windows (`x64`)**:
- **CI (`.github/workflows/ci.yml`)**: Runs `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` (**90 tests**) on `macos-latest` and `windows-latest`.
- **Release (`.github/workflows/release.yml`)**: Builds release binaries, bundles platform PDFium (`libpdfium.dylib` / `pdfium.dll`), smoke-tests the CLI, and packages:
  - `PDF_Agent_Rust-<version>-macos-arm64.zip` (`PDF_Agent_Rust.app` + `pdf_agent_cli` + `libpdfium.dylib`)
  - `PDF_Agent_Rust-<version>-windows-x64.zip` (`pdf_agent_app.exe` + `pdf_agent_cli.exe` + `pdfium.dll`)
  - `SHA256SUMS.txt` (published automatically to GitHub Releases on `v*` tags)

After unzipping a release package, open **Settings → Download / Verify OCR + Math Models** to fetch and SHA-256 verify the base and formula assets (~188 MB) automatically (set `HF_ENDPOINT` if using a mirror).

## Prerequisites (Building from Source)

- **Rust** ≥ 1.88 (edition 2021; `Cargo.lock` tracked for reproducible builds)
- **PDFium** dynamic library (auto-discovered from `PDFIUM_DYNAMIC_LIB_PATH`, executable dir, `./`, OS app support `lib/`, or system paths):
  - macOS: `~/Library/Application Support/pdf-agent-rust/lib/libpdfium.dylib`
  - Windows: `%LOCALAPPDATA%\pdf-agent-rust\lib\pdfium.dll`
  - Linux: `~/.local/share/pdf-agent-rust/lib/libpdfium.so`
- **ONNX Models** (~25 MB base, ~118 MB for math recognition and ~45 MB for detection) — either download via the in-app Settings button or follow [models/README.md](models/README.md) for exact paths and SHA-256 checksums.

## Quick Start

### Windows x64 daily launch

Double-click `Start-PDF-Agent.cmd` in this checkout. This is a source launcher
and requires the Rust MSVC toolchain, Visual C++ build tools, PowerShell, tar.exe
and network access for the first build. It runs an incremental locked debug build,
checks a pinned PDFium archive and DLL, and downloads four base assets and
four Pix2Text files into `.pdf-agent-runtime/` with SHA-256 verification.
Startup opens the three base ONNX sessions in sequence and checks the dictionary.
The formula encoder and decoder load only on demand during conversion.
Verified downloads are reused. No permanent environment variables are set.

The launcher selects its cache for this process. An explicit model directory saved
in desktop Settings takes precedence. Clear that field and save to use the launcher
cache. If a PDFium checksum fails, startup stops and preserves the suspect file.
Check it before moving it aside. A manually started executable has no launcher
environment and uses [standard runtime discovery](models/README.md).

Run the same entry point from PowerShell for setup and diagnostics.

```powershell
.\scripts\start-windows.ps1 -Mode Prepare
.\scripts\start-windows.ps1 -Mode Smoke
.\scripts\start-windows.ps1 -Mode Test -PaperDirectory ..\..\Ref_Repositories\Paper2PPT\paper\pdf
```

Smoke opens an iced window, renders the first page of the scanned fixture,
runs the normal conversion job, checks the recognized title and, when installed, the math model's fraction in Markdown and
closes. It skips saved settings, keyring access and history writes. Test also
runs the workspace tests with mandatory PDFium. The optional paper directory
adds thirteen CLI export checks plus three image-only fallback checks using Python 3.9+ and a fresh target subdirectory.

### Equation recovery

Native glyph positions support adjacent indices, signed exponents, paired
limits (including two glyphs in one span), postfix hats and stacked fractions.
Rows with a clear continuation or paired fraction definitions can be reconstructed
as LaTeX `aligned` blocks. Ambiguous arrangements retain the original lines
and a review marker. Check the source before relying on inferred symbols.

For raster-only scans, [Pix2Text-MFD](https://huggingface.co/breezedeus/pix2text-mfd)
checks the page for inline and display expressions missed by general layout.
The converter keeps larger aligned derivations together. It enhances faint
crops, checks short suspicious OCR fragments and sends candidate regions to
[Pix2Text-MFR](https://huggingface.co/breezedeus/pix2text-mfr). For inline math
it re-reads the surrounding text and inserts `$...$` only when both boundaries
agree with the original line. Ambiguous lines can retain flattened text.

Successful predictions have review flags and source links. Keep the assets
folder with the Markdown. If recognition fails, the display crop remains
visible. Set `PDF_AGENT_FORMULA_OCR=off` to skip formula downloads and inference.
The CLI uses local assets and does not download models.

For **non-commercial handwriting recognition**, run
`.\scripts\start-windows.ps1 -Handwriting`. This opt-in mode downloads
~170 MB of additional weights on first use. See [model licenses, setup and the
handwriting comparison](models/README.md#optional-handwriting-mode). Review
signs, scripts and similar letters against the original scan.

Image-only scans with several clear baselines are automatically deskewed
during local conversion. The search covers ±10 degrees in 0.25-degree steps.
A weak peak, near-horizontal page or sparse scan is left alone. The original
PDF, source images and PDF-point coordinates stay in their original orientation.
This does not handle perspective distortion or sideways pages.

For display math, the converter separates clear OCR prose above or below the
math rows. It checks whitespace and leading equality signs before reading
continuations individually. It emits a single `aligned` block only after
verifying all rows, and retains the original prediction or source crop otherwise.

The default regression checks 27 display and 4 inline expressions across seven
raster-only math fixtures. Cases include a three-row derivation at +4.5, -6 and 0 degrees, 100 DPI
compression, faint Gaussian-blurred formulas, pen strokes, two formulas on one
line and adjacent ordinary text. Three fallback runs check source preservation.
The suite also checks the order of selected native IR3 derivations.

### Build & Test

```bash
# Run clippy & full workspace tests
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Build optimized release binaries
cargo build --release --locked --workspace
```

### Markdown quality checks

Use local auto mode first. Install PDFium and the four verified assets described in
[models/README.md](models/README.md). Without PDFium the fallback can lose word
spacing and cannot render OCR crops. No cloud provider is needed for these checks.

Run the geometry tests without models, then exercise the CLI with the five repository
fixtures and two external papers. In PowerShell, with the standard model and library
paths configured, run the following from the repository root. The final command needs
Python 3.9+ with only the standard library. Supply a new output directory on every run.

```powershell
cargo test --locked -p pdf_agent_core --test markdown_quality
$env:PDF_AGENT_REQUIRE_PDFIUM = "1"
cargo test --workspace --locked
cargo build --locked -p pdf_agent_cli
python scripts/check_markdown_quality.py ../../Ref_Repositories/Paper2PPT/paper/pdf target/quality-run-01
```

The script checks page sequence, nonempty bodies, linked PNGs, reading order,
selected equations and table values. It expects the 15-page attention_is_all_you_need.pdf
and 31-page ir3.pdf. These checks do not measure whole-document accuracy.

Inspect Markdown source comments starting with `Review page` against the PDF.
Coordinates are in points from the top left. Detected equations and tables lacking
text use PNG crops. Stacked fractions and scripts are inferred from layout and can
be wrong. A spanning table label occupies the first covered column. An empty
selection fails conversion, while pages without extracted blocks in a mixed document
receive comments, including blank pages or pages whose tables were merged.

Desktop batch conversion writes each document under `<stem>_output/` and rejects
duplicate stems in a batch. Use a separate destination folder for each single-file
CLI export to avoid collisions between page-local image names. Explicit VLM mode
requires a configured vision provider. In batch mode this can send pages from every
selected PDF to that provider. Use auto mode for local-only processing.

### Run the Desktop App

```bash
cargo run --release -p pdf_agent_app
```

### Run the CLI

```bash
# Auto mode (native extraction + regional/full-page OCR fallback + PNG figure export)
cargo run --release -p pdf_agent_cli -- --input sample.pdf --output output.md --ocr-mode auto --format markdown

# Supported flags: --ocr-mode <auto|always|never|accurate|vlm|auto+vlm> --format <markdown|json|html> --password <PW> --llm-provider <ollama|openai|...> --llm-model <MODEL> --verbose
```

## Verified Benchmark Snapshot (Apple Silicon `arm64`, Release Build)

Measured with `/usr/bin/time -l ./target/release/pdf_agent_cli` across 6 real PDF archetypes using the default Apache 2.0 stack (PDFium persistent worker + object-precheck native fast-path + chunked stage-first `PP-DocLayout-S` / width-bucketed batched `PP-OCRv5_mobile`):

| Sample Archetype | Mode | Wall Time | Peak Memory Footprint | Highlights |
| --- | --- | --- | --- | --- |
| Native English (`native_sample.pdf`) | `auto` (fast-path) | **`0.06s`** | **`21 MB`** | Zero-ONNX PDFium fast-path, headings + bullet list |
| Native Chinese 2-Col + Table (`native_chinese_2col.pdf`) | `auto` (fast-path) | **`0.02s`** | **`25 MB`** | CIDFont + Kangxi norm + XY-Cut 2-col + GFM table |
| Hybrid Native + Scanned Table (`hybrid_sample.pdf`) | `auto` | `2.34s` | `590 MB` | Object pre-check detects embedded image → regional 192-DPI crop OCR |
| 100% Scanned Bilingual (`scanned_sample.pdf`) | `auto` | `2.25s` | `729 MB` | Full CN+EN OCR with batched CTC recognition |
| 6-Page Scanned Bilingual (`scanned_6pages.pdf`) | `auto` | **`3.98s`** (`0.66s/p`) | `997 MB` | Chunked stage-first execution (**3.5×–3.7× faster** vs per-page reload) |
| 2-Page Math + PUA Garbled Fallback (`math_and_garbled_sample.pdf`) | `auto` | `2.43s` | `671 MB` | Clean `$$` LaTeX display math + Gate-1 PUA OCR recovery |

> Note: Clean born-digital pages verified by PDFium object pre-check (zero large images, zero Form XObjects, `< 12` vector paths, clean text) skip rasterization and ONNX layout automatically (`~50×–90×` faster, `~20×` lower RAM). Use `--ocr-mode accurate` to force ONNX layout on every page, or `--ocr-mode vlm` / `auto+vlm` with local **Ollama** vision models (`qwen2.5vl:7b`, `minicpm-v`, etc.).

## Configuration & Keyboard Shortcuts

Configure via the **Settings** tab (persisted to OS standard SQLite storage; API keys saved exclusively in OS Keyring):

| Setting | Default | Description |
| --- | --- | --- |
| OCR Mode | `auto` | `auto` / `always` / `never` / `accurate` / `vlm` / `auto+vlm` |
| Output Format | `markdown` | `markdown` / `json` / `html` |
| Page Range | `all` | `all` or custom ranges such as `1-3, 5` |
| Models Directory | Auto | Optional override for local ONNX models directory |
| LLM Provider | `mock` | `mock` / `openai` / `gemini` / `anthropic` / `ollama` |
| Daily Token Limit | `50000` | Daily token quota threshold for Tier-3 LLM patching |

**Desktop Shortcuts**: `Cmd/Ctrl + O` Open PDF · `Cmd/Ctrl + S` Export Markdown · `Cmd/Ctrl + Z` Undo · `Cmd/Ctrl + Shift + Z` / `Y` Redo · `Cmd/Ctrl + + / - / 0` PDF Zoom.

See [docs/roadmap.md](docs/roadmap.md) for the full development roadmap.

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) for details.
