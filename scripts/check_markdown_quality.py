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


# Ground truth for raster-only PDFs. Ignore TeX spacing and delimiter sizing,
# but compare all variables, signs, scripts, fraction groups and row boundaries.
EXPECTED = {
    "scanned_equation.pdf": [
        r"f(x)=\frac{x^{2}+1}{x+3}",
        r"(x+1)^{2}=x^{2}+2x+1.",
    ],
    # A 100 DPI scan compressed at JPEG quality 65.
    "scanned_low_res.pdf": [
        r"\Phi(x)=\frac{1}{\sqrt{2\pi}}{\int}_{-\infty}^{x}e^{-t^{2}/2}dt",
        r"{\frac{d}{dx}}\mathrm{ln}(x^{2}+1)={\frac{2x}{x^{2}+1}}",
        r"\sum_{n=0}^{\infty}r^{n}=\frac{1}{1-r}",
        r"\bar{x}=\frac{1}{n}{\sum_{i=1}^{n}}x_{i}",
    ],
    "scanned_calculus.pdf": [
        r"\int_{-\infty}^{\infty}e^{-x^{2}}dx=\sqrt{\pi}",
        r"\sum_{k=1}^{\infty}\frac{1}{k^{2}}=\frac{\pi^{2}}{6}",
        r"f^{\prime}(x)=\lim_{h\to0}\frac{f(x+h)-f(x)}{h}",
        r"x=\frac{-b\pm\sqrt{b^{2}-4ac}}{2a}",
        r"\begin{aligned}{F(t)=}&{{}\int_{0}^{t}(x+1)^{2}dx}\\"
        r"{=}&{{}\int_{0}^{t}(x^{2}+2x+1)dx}\\"
        r"{=}&{{}\frac{t^{3}}{3}+t^{2}+t}\\\end{aligned}",
    ],
}


# These scans exercise low contrast, original blue pen strokes, multiple
# equations in a sentence, and prose that must remain ordinary text.
MIXED = {
    "scanned_mixed.pdf": (
        [r"a^{2}+b^{2}=c^{2}", r"f(x)=x^{3}-2x"],
        [r"\int_{0}^{1}x^{2}dx={\textstyle\frac{1}{3}}", r"y=x^{2}+3",
         r"S_{n}=\sum_{i\mathop{=}1}^{n}i^{2}"]),
    "scanned_inline.pdf": ([r"x^{2}+y^{2}=r^{2}", "y=2x"], []),
    "scanned_faint.pdf": ([], [
        r"\frac{x^{2}+1}{x+2}=y", r"\int_{0}^{1}x^{3}dx=\frac{1}{4}",
        r"x^{2}+y^{2}=r^{2}", r"S=\sum_{k=1}^{n}k^{2}"]),
}


def check_deskew(text):
    # The same derivations with opposite tilts and one upright control.
    expected = [
        r"\begin{aligned}g(x)&=(x+1)(x-1)\\&=x^{2}-x+x-1\\&=x^{2}-1\end{aligned}",
        r"\begin{aligned}I&=\int_{0}^{1}x^{2}dx\\&=\frac{1}{3}\end{aligned}",
        r"z=\sqrt{a^{2}+b^{2}}",
    ]
    pages = re.split(r"(?m)^<!-- Page \d+ -->$", text)[1:]
    for number, page in enumerate(pages, 1):
        formulas = re.findall(r"\$\$\n(.*?)\n\$\$", page, re.S)
        actual = [re.sub(r"\\[!,;]|\s", "", expr) for expr in formulas]
        require(actual == expected, f"Page {number}: incorrect derivation {actual!r}")
        require(page.count("[Original formula]") == 3, f"Page {number}: duplicate/missing source")
        prose = re.split(r"\$\$\n.*?\n\$\$", page, flags=re.S)
        for idx, phrase in [(0, "The following calculation uses the product rule."),
                            (0, "Each line contributes to the same expression."),
                            (1, "terms cancel exactly."),
                            (1, "An independent result follows below."),
                            (2, "This sentence must remain outside the equation."),
                            (2, "A new paragraph begins here.")]:
            require(phrase in prose[idx] and page.count(phrase) == 1,
                    f"Page {number}: misplaced or missing {phrase}")
    print("Deskew: 9 formula blocks and surrounding prose verified.")


def check_mixed(pdf, text):
    def compact(expr):
        return re.sub(r"\\[!,]|\s", "", expr)

    display = re.findall(r"\$\$\n(.*?)\n\$\$", text, re.S)
    prose = re.sub(r"\$\$\n.*?\n\$\$", "", text, flags=re.S)
    inline = re.findall(r"\$([^$\n]+)\$", prose)
    actual = (list(map(compact, inline)), list(map(compact, display)))
    require(actual == MIXED[pdf.name], f"{pdf}: wrong placement or content {actual}")
    count = len(display) + len(inline)
    require(text.count("[Original formula]") == count, f"{pdf}: missing or duplicate sources")
    require("![Image]" not in text and "[Original scan, page 1]" in text, f"{pdf}: wrong images")
    print(f"{pdf.name}: {len(display)} display, {len(inline)} inline matched", flush=True)


def check_formulas(pdf, text):
    expressions = re.findall(r"\$\$\n(.*?)\n\$\$", text, re.S)
    actual = [re.sub(r"\\(?:left|right|!|,)|\s", "", s) for s in expressions]
    require(actual == EXPECTED[pdf.name], f"{pdf}: unexpected LaTeX {actual}")
    require(text.count("[Original formula]") == len(actual), f"{pdf}: missing source crops")
    require("x2 + 1 f" not in text, f"{pdf}: flat OCR presented as math")
    print(f"{pdf.name}: {len(actual)} formula blocks matched", flush=True)


def convert(cli, pdf, dest, page_count, fallback=False, handwriting=None):
    env = os.environ.copy()
    # Printed formula references target the default decoder.
    env.pop("PDF_AGENT_HANDWRITING_DIR", None)
    if handwriting:
        env["PDF_AGENT_HANDWRITING_DIR"] = str(handwriting)
    if fallback:
        env["PDF_AGENT_FORMULA_OCR"] = "off"
    folder = dest / (pdf.stem + ("_fallback" if fallback else ""))
    folder.mkdir(parents=True)
    output = folder / (pdf.stem + ".md")
    subprocess.run([cli, "--input", pdf, "--output", output, "--ocr-mode", "auto"],
                   cwd=ROOT, check=True, env=env)
    text = output.read_text(encoding="utf-8")
    pages = re.split(r"(?m)^<!-- Page (\d+) -->$", text)
    require(pages[1::2] == [str(i+1) for i in range(page_count)], f"{pdf}: page sequence")
    for index, body in enumerate(pages[2::2], 1):
        body = re.sub(r"<!--.*?-->", "", body, flags=re.S)
        require(body.strip(), f"{pdf}: empty page {index}")
    images = re.findall(r"(?:!\[Image\]|\[Original formula\]|\[Original scan, page \d+\])\((assets/[^)]+)\)", text)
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
            "SCANNED MATH NOTES", "[Original formula](assets/p1_formula1.png)", "(1)",
            "[Original formula](assets/p1_formula2.png)", "(2)", "[Original scan, page 1](assets/p1_scan.png)"]),
        (FIXTURES / "scanned_low_res.pdf", 1, [
            "p1_formula1.png", "(1)", "p1_formula2.png", "(2)", "p1_formula3.png", "(3)",
            "p1_formula4.png", "(4)", "p1_scan.png"]),
        (FIXTURES / "scanned_calculus.pdf", 2, [
            "p1_formula1.png", "(1)", "p1_formula2.png", "(2)", "p1_formula3.png", "(3)",
            "p1_formula4.png", "(4)", "p1_scan.png", "p2_formula1.png", "p2_scan.png"]),
        (FIXTURES / "scanned_skew.pdf", 3, []),
        (FIXTURES / "scanned_mixed.pdf", 1, [
            "The identity $", "$ holds for this triangle.", "We define $", "$ for every real number.",
            "A note in blue ink follows.", "This sentence has no mathematics."]),
        (FIXTURES / "scanned_inline.pdf", 1, [
            "Using $", "$ and $", "$ gives the result.", "Seven groups completed the test in 2025.",
            "Revision 3.14 was used for the final experiment."]),
        (FIXTURES / "scanned_faint.pdf", 1, ["Consider the following expression."]),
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
        if pdf.name == "scanned_skew.pdf":
            check_deskew(text)
        if pdf.name in MIXED:
            check_mixed(pdf, text)
        if pdf.name in EXPECTED:
            check_formulas(pdf, text)
            fallback = convert(args.cli.resolve(), pdf.resolve(), args.output.resolve(), count, fallback=True)
            require("$$" not in fallback and "x2 + 1 f" not in fallback, "flat OCR presented as math")
            require(fallback.count("![Image](assets/") == len(EXPECTED[pdf.name]),
                    f"{pdf}: incorrect fallback crop count")
            for marker in markers:
                require(marker.replace("[Original formula]", "![Image]") in fallback,
                        f"{pdf}: missing fallback marker {marker}")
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
    print(f"All {len(samples)} Markdown regression samples and {len(EXPECTED)} fallback checks passed.")


if __name__ == "__main__":
    main()
