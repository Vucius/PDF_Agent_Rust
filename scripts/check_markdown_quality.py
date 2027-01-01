"""Run the offline Markdown regression corpus in a fresh output directory.

Build with cargo build --locked -p pdf_agent_cli. Set PDFIUM_DYNAMIC_LIB_PATH
and PDF_AGENT_MODELS_DIR as described in models/README.md. Then run
python scripts/check_markdown_quality.py PATH_TO_PAPER2PPT/paper/pdf NEW_OUT_DIR
"""
import argparse
from pathlib import Path
import os
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "crates/pdf_agent_pdf/tests/fixtures"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def convert(cli, pdf, dest, page_count):
    folder = dest / pdf.stem
    folder.mkdir()
    output = folder / (pdf.stem + ".md")
    subprocess.run([cli, "--input", pdf, "--output", output, "--ocr-mode", "auto"],
                   cwd=ROOT, check=True)
    text = output.read_text(encoding="utf-8")
    pages = re.split(r"(?m)^<!-- Page (\d+) -->$", text)
    require(pages[1::2] == [str(i+1) for i in range(page_count)], f"{pdf}: page sequence")
    for index, body in enumerate(pages[2::2], 1):
        body = re.sub(r"<!--.*?-->", "", body, flags=re.S)
        require(body.strip(), f"{pdf}: empty page {index}")
    images = re.findall(r"(?:!\[Image\]|\[Original scan, page \d+\])\((assets/[^)]+)\)", text)
    for name in images:
        with (folder / name).open("rb") as image:
            require(image.read(8) == b"\x89PNG\r\n\x1a\n", f"{pdf}: invalid {name}")
    print(f"{pdf.name}: {page_count} pages, {len(images)} image links", flush=True)
    return text


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("papers", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cli", type=Path, default=ROOT / "target/debug" /
                        ("pdf_agent_cli.exe" if os.name == "nt" else "pdf_agent_cli"))
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    samples = [
        (FIXTURES / "digital_article.pdf", 2, ["DIGITAL_PAGE_TWO_OK"]),
        (FIXTURES / "embedded_figure.pdf", 1, ["![Image](assets/"]),
        (FIXTURES / "scanned_image_only.pdf", 1, ["SCANNED DOCUMENT PAGE"]),
        (FIXTURES / "scanned_equation.pdf", 1, [
            "SCANNED MATH NOTES", "![Image](assets/p1_formula1.png)", "(1)",
            "![Image](assets/p1_formula2.png)", "(2)", "[Original scan, page 1](assets/p1_scan.png)"]),
        (FIXTURES / "two_col_and_table.pdf", 1, [
            "LEFT_COL_SECOND_SENTENCE", "RIGHT_COL_FIRST_SENTENCE",
            "| Component | Backend | License |"]),
        (args.papers / "attention_is_all_you_need.pdf", 15, [
            "Attention Is All You Need", r"\frac{QK^{T}}{\sqrt{d_{k}}}",
            "| base | 6 | 512 | 2048 | 8 | 64 | 64 | 0.1 | 0.1 | 100K | 4.92 | 25.8 | 65 |"]),
        (args.papers / "ir3.pdf", 31, [
            r"\gamma_{k} =\frac{ku}{1 - ku}",
            r"\kappa_{\infty} (A) = \| A^{-1} \|_{\infty}",
            r"\widehat{d}_{i} = (I + u_{s} E_{i} )d_{i}",
            r"b - A\widehat{x}_{i}",
            r"\begin{aligned}", r"&= u_{s} E_{i} A^{-1}", r"\end{aligned}",
            r"\gamma^{r}_{p}", r"\quad (3.5)",
            r"\widehat{x}_{i+1} = \widehat{x}_{i} + \widehat{d}_{i}",
            r"\quad (3.7)",
            r"&\quad + u_{s} \frac{c_{1} \kappa_{\infty} (A) + c_{2}}{1 - c_{1} \kappa_{\infty} (A)u_{s}}",
            r"\alpha_{i} &=", r"\beta_{i} &="]),
    ]
    for pdf, count, markers in samples:
        text = convert(args.cli.resolve(), pdf.resolve(), args.output.resolve(), count)
        if pdf.name == "scanned_image_only.pdf":
            require("[Original scan, page 1](assets/p1_scan.png)" in text, "Missing full scan link")
        if pdf.name == "scanned_equation.pdf":
            require("$$" not in text and "x2 + 1 f" not in text, "flat OCR presented as math")
        if pdf.name == "ir3.pdf":
            groups = re.findall(r"\\begin\{aligned\}(.*?)\\end\{aligned\}", text, re.S)
            require(len(groups) == text.count(r"\begin{aligned}") == text.count(r"\end{aligned}"),
                    "Unbalanced alignment markers")
            require(any(group.count(r"\frac{") >= 3 and group.count("&") >= 5 for group in groups),
                    "Missing multi-step derivation with three fractions")
        offset = 0
        for marker in markers:
            pos = text.find(marker, offset)
            require(pos >= 0, f"{pdf}: missing or out of order: {marker}")
            offset = pos + len(marker)
    print("All seven Markdown regression samples passed.")


if __name__ == "__main__":
    main()
