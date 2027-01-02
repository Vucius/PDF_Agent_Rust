# Local ONNX Models & PDFium Runtime Setup

Do **not** commit binary `.onnx`, `.onnx.data`, or platform PDFium libraries (`.dylib` / `.dll` / `.so`) into Git.

> **Deprecation Note**: Legacy `convert_models.py` (which exported Surya v1 1.1 GB encoder-decoder weights) is kept only for historical reference and is no longer used. Base OCR uses **Apache 2.0** lightweight ONNX models (~25 MB). Local formula recognition uses **MIT** Pix2Text-MFR (~118 MB).

## 1. Model Directory Resolution Order

`ModelConfig::resolve_models_dir()` locates model files in the following priority order:

1. Explicit `ModelConfig::models_dir` setting (configurable in Desktop Settings → Models Directory)
2. `PDF_AGENT_MODELS_DIR` (or `PPT_AGENT_MODELS_DIR`) environment variable
3. OS standard application data directory (if present):
   - **macOS**: `~/Library/Application Support/pdf-agent-rust/models`
   - **Windows**: `%LOCALAPPDATA%\pdf-agent-rust\models`
   - **Linux**: `$XDG_DATA_HOME/pdf-agent-rust/models` or `~/.local/share/pdf-agent-rust/models`
4. Workspace `./models` fallback

## 2. Recommended Apache 2.0 Lightweight Models (~25.1 MB Total)

| Component | Default Relative Path | Size | Upstream Source (Apache 2.0) | SHA-256 |
| --- | --- | --- | --- | --- |
| Layout Detection (Default · Fast) | `layout/pp_doclayout_s.onnx` | 4.69 MB | `m92/pp-doclayout-s-onnx` (`inference.onnx`, 480×480 PicoDet-S) | `5e1c67a1624fcb6073762f7b0f1950144e21b97e7bb74312b41849c961e8ea96` |
| Layout Detection (Optional · High-Acc) | `layout/pp_doclayout.onnx` | 32.03 MB | `Ralutet/PP-DocLayout-L-onnx-int8` (640×640 RT-DETR-L) | — |
| Text-Line Detection | `detection/pp_ocrv5_det.onnx` | 4.60 MB | `PaddlePaddle/PP-OCRv5_mobile_det_onnx` (`inference.onnx`, DBNet) | `a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d` |
| CTC Text Recognition | `recognition/pp_ocrv5_rec.onnx` | 15.77 MB | `PaddlePaddle/PP-OCRv5_mobile_rec_onnx` (`inference.onnx`, SVTR-LCNet) | `da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092` |
| Character Dictionary | `recognition/ppocr_keys.txt` | 73 KB | Extracted from `PP-OCRv5_mobile_rec_onnx/inference.yml` (`character_dict`, 18,383 tokens) | `d1979e9f794c464c0d2e0b70a7fe14dd978e9dc644c0e71f14158cdf8342af1b` |

### Formula recognition on raster-only scans

The launcher and Settings downloader pin [Pix2Text-MFR](https://huggingface.co/breezedeus/pix2text-mfr)
to revision `bea257edb2653f2ae413b084f2ac0e8299d08df0`. Use the same revision for all three files.

| File under the models directory | SHA-256 |
| --- | --- |
| [`formula/encoder_model.onnx`](https://huggingface.co/breezedeus/pix2text-mfr/resolve/bea257edb2653f2ae413b084f2ac0e8299d08df0/encoder_model.onnx) | `bd8d5c322792e9ec45793af5569e9748f82a3d728a9e00213dbfc56c1486f37d` |
| [`formula/decoder_model.onnx`](https://huggingface.co/breezedeus/pix2text-mfr/resolve/bea257edb2653f2ae413b084f2ac0e8299d08df0/decoder_model.onnx) | `fd0f92d7a012f3dae41e1ac79421aea0ea888b5a66cb3f9a004e424f82f3daed` |
| [`formula/tokenizer.json`](https://huggingface.co/breezedeus/pix2text-mfr/resolve/bea257edb2653f2ae413b084f2ac0e8299d08df0/tokenizer.json) | `3e2ab757277d22639bec28c9d7972e352d3d1dba223051fa674002dc5ab64df3` |

Set `PDF_AGENT_FORMULA_OCR=off` to opt out of download and inference.
If the optional files are missing offline, base OCR can still run. The CLI
uses installed files directly. Use the launcher or Settings to verify their
checksums. The encoder accepts a bicubic 384×384 RGB crop normalized to
[-1, 1] in NCHW order. The decoder consumes the complete token prefix and
encoder hidden states. Decoding is bounded to 256 steps per region. A geometric
mean token probability below 0.85 triggers image fallback. This score is not
a calibrated estimate of mathematical correctness.

### Math detection

The separate [Pix2Text-MFD](https://huggingface.co/breezedeus/pix2text-mfd)
detector uses [this pinned ONNX file](https://huggingface.co/breezedeus/pix2text-mfd/resolve/fc3797af79391c32ed0d56f8b5f437b5a49271be/mfd-v20240618.onnx)
as `formula/mfd.onnx` (44.6 MB, SHA-256
`51a8854743b17ae654729af8db82a630c1ccfa06debf4856c8b28055f87d02c1`).
The model card lists MIT while the embedded ONNX metadata names AGPL-3.0.
Check the applicable upstream terms before redistribution. No weights are bundled.
If this detector is unavailable, layout crops and the bounded OCR rescue pass
still work. Detection uses a 1280-pixel long edge, stride-32 padding and
overlap suppression. Up to 96 regions are retained per page. A separate check
tries up to four short or symbol-bearing OCR lines on each scan.

### Optional handwriting mode

For non-commercial use, Windows users can opt into Wei Zhuo's
[Screen2TeX-Student-104M](https://huggingface.co/wei2hu0/screen2tex-student-104m)
with `.\scripts\start-windows.ps1 -Handwriting`. The launcher pins the
encoder, single-step decoder, vocabulary and license from revision
`669316ba1d567edcafa84034f6b491aeef4b9f22`. These files are licensed under
[CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) and
download only with the switch. The ordinary launcher does not enable this
backend just because the files are cached. For manual installations point
`PDF_AGENT_HANDWRITING_DIR` at the folder containing `encoder.int8.onnx`,
`decoder.int8.onnx` and `vocab.json`. Keep the base and Pix2Text assets available.

This mode tries the handwriting recognizer first on each candidate. Ink bounds,
grayscale resizing and 16-pixel padding feed a cached eight-layer decoder with a
256-step limit. A weak or malformed result triggers a second pass at a smaller
input area. A valid first reading is replaced only if the alternative scores
at least 0.01 higher and preserves the number of equal signs or adds more.
Below a mean token score of 0.80, on malformed LaTeX, or if the
optional backend fails, the ordinary Pix2Text recognizer takes over. These are
heuristic gates, not probabilities of a correct transcription.

### Reproduce the optional handwriting comparison

Run from the repository root with Python 3.9+ and Pillow. The script downloads
the first 24 public JPEGs from the [CROHME2019 test split](https://huggingface.co/datasets/Kitajiang/test2_CROHME2019),
checks their hashes, builds three raster-only PDFs and runs the local CLI. The
samples stay under the specified new output directory. A changed dataset viewer
encoding can require a new audit of the image hashes.

```powershell
.\scripts\start-windows.ps1 -Mode Prepare -Handwriting
$env:PDF_AGENT_MODELS_DIR = (Resolve-Path .pdf-agent-runtime/models).Path
$env:PDFIUM_DYNAMIC_LIB_PATH = (Resolve-Path .pdf-agent-runtime/pdfium-8244/bin/pdfium.dll).Path
python -B scripts/check_handwriting.py target/handwriting-comparison
```

The comparison normalizes spacing, braces around single-character scripts
and equivalent inequality commands. On the original six samples the default
backend matched 3/6 and handwriting mode matched 6/6. The latter matched 12/12
additional development examples and 5/6 separately held-out examples. Sample
23 was missed during formula detection. Ordered comparison counts a missing
formula as a miss without shifting all subsequent results. These small sets
do not estimate overall handwriting accuracy.

### Input / Output Conventions

- **`PP-DocLayout-S` / `M`** (2-input PicoDet-GFL): `image` `[1, 3, 480, 480]` (or `640×640`) ImageNet RGB + `scale_factor` `[1, 2]` → `[N, 6]` (`class_id, score, x0, y0, x1, y1`)
- **`PP-DocLayout-L`** (3-input RT-DETR): `im_shape` `[1, 2]` + `image` `[1, 3, 640, 640]` `[0, 1]` RGB + `scale_factor` `[1, 2]` → `[N, 6]`
- **`PP-OCRv5_mobile_det`**: `[1, 3, H, W]` (stride 32, BGR ImageNet) → `[1, 1, H, W]` DBNet probability map
- **`PP-OCRv5_mobile_rec`**: `[1, 3, 48, W]` (BGR `[-1, 1]`, dynamic width) → `[1, T, 18385]` single-pass CTC logits (`0` = blank, `1..=18383` = `ppocr_keys.txt`, `18384` = space)

Sessions are staggered and unloaded on demand when `lazy_unload_ocr = true` so Layout, Detection, and Recognition weights do not overlap in RAM.

## 3. PDFium Native Library Placement

`pdf_agent_pdf` automatically discovers PDFium in this order:
1. `PDFIUM_DYNAMIC_LIB_PATH` environment variable (file or directory)
2. Same directory as the executable / current working directory (`./`)
3. OS standard application data library directory:
   - **macOS**: `~/Library/Application Support/pdf-agent-rust/lib/libpdfium.dylib`
   - **Windows**: `%LOCALAPPDATA%\pdf-agent-rust\lib\pdfium.dll`
   - **Linux**: `~/.local/share/pdf-agent-rust/lib/libpdfium.so`
4. System library search paths (`/opt/homebrew/lib`, `/usr/local/lib`, etc.)

You can check PDFium and model file availability directly inside the Desktop App **Settings → Local Runtime & Models Status** panel.
