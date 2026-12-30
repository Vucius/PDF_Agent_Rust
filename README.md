# PDF_Agent_Rust

A high-performance, zero-Python cross-platform desktop **PDF → Markdown / JSON / HTML conversion & human-in-the-loop proofreading workbench** written in Rust. Built on a layered pipeline inspired by [Marker](https://github.com/VikParuchuri/marker) with an `iced 0.12` native desktop UI, it pairs native PDF extraction (PDFium C++ primary + `lopdf` fallback) with lightweight **Apache 2.0** ONNX models (`PP-DocLayout-S` + `PP-OCRv5_mobile`) and optional local block-level multimodal LLM patching.

## Features

- **Hybrid Native + Regional OCR Pipeline** — Extracts native text with full CIDFont / ToUnicode CMap / CJK support via PDFium C++ (`lopdf` fallback) and normalizes Kangxi & CJK Radicals Supplement glyphs; a 3-gate `QualityChecker` (PUA/garbled ratio, line overlap, 96-DPI layout coverage) triggers full-page or **regional 192-DPI crop OCR** only where needed.
- **Encrypted PDF Support** — Opens password-protected RC4/AES-128/AES-256 PDFs natively via PDFium (`--password` in CLI, in-memory password unlock prompt in the desktop app; passwords are never persisted to disk).
- **Lightweight Apache 2.0 ONNX Stack (~25.1 MB Total) + One-Click Downloader** — Auto-discovers `PP-DocLayout-S` (4.69 MB FP32 PicoDet-S, also compatible with `PP-DocLayout-M`/`L`), `PP-OCRv5_mobile_det` (4.60 MB DBNet), `PP-OCRv5_mobile_rec` (15.77 MB SVTR CTC), and 18,383-token CJK+EN dictionary with staggered session unloading (`lazy_unload_ocr`). Includes a built-in **Settings → Download / Verify Lightweight Models** button with pure-Rust FIPS 180-4 SHA-256 verification, atomic `.part` writes, and optional `HF_ENDPOINT` mirror support.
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

After unzipping a release package, open **Settings → Download / Verify Lightweight Models (~25 MB, Apache 2.0)** to fetch and SHA-256 verify all 4 ONNX models automatically (set `HF_ENDPOINT` if using a mirror).

## Prerequisites (Building from Source)

- **Rust** ≥ 1.88 (edition 2021; `Cargo.lock` tracked for reproducible builds)
- **PDFium** dynamic library (auto-discovered from `PDFIUM_DYNAMIC_LIB_PATH`, executable dir, `./`, OS app support `lib/`, or system paths):
  - macOS: `~/Library/Application Support/pdf-agent-rust/lib/libpdfium.dylib`
  - Windows: `%LOCALAPPDATA%\pdf-agent-rust\lib\pdfium.dll`
  - Linux: `~/.local/share/pdf-agent-rust/lib/libpdfium.so`
- **Lightweight ONNX Models** (~25.1 MB total, Apache 2.0) — either download via the in-app Settings button or follow [models/README.md](models/README.md) for exact paths and SHA-256 checksums.

## Quick Start

### Build & Test

```bash
# Run clippy & full workspace tests (90 unit + integration tests)
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Build optimized release binaries
cargo build --release --locked --workspace
```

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
