"""Compare both local OCR modes on the first six CROHME2019 test samples.

This optional test requires Pillow, a prepared local runtime, and access to
the public Hugging Face dataset viewer. No document or output is uploaded.
"""
import argparse
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import re
from urllib.parse import urlsplit
from urllib.request import urlopen

from PIL import Image

from check_markdown_quality import ROOT, convert, require

URL = ("https://datasets-server.huggingface.co/first-rows?"
       "dataset=Kitajiang/test2_CROHME2019&config=CROHME2019&split=test")
DIGESTS = [
    "93d0f9e75a79da767a6116eb1c0690b0f740f16b51950efb85cc56b30f8f0caf",
    "8bfbee378e2e422b093eb1e314ee71738fc9b7093f69aebdee0a875d7d1f7a86",
    "0e3dd4a3cf6c45acd4939ab368d29455dd7ba99c122dff3f3078d0b6b72bcfcc",
    "84bf7c7e61b40cac9a9c9c4a3785432243e061f72583759e9b7e9908ec48c1ab",
    "9c23f1333c6d5abfc9a3ade06852dd138e2e1441afa3d9551c7587e4a9775c3d",
    "45c7559d70a42496543b7f35652122ce3091c5b371030320da2b7bb4a4b15922",
]


def make_page(pdf):
    page = Image.new("RGB", (1450, 2050), "white")
    with urlopen(URL, timeout=30) as response:
        rows = json.load(response)["rows"]
    labels = []
    for n, digest in enumerate(DIGESTS):
        row = rows[n]["row"]
        src = row["image"]["src"]
        url = urlsplit(src)
        require(url.scheme == "https" and url.hostname == "datasets-server.huggingface.co",
                "Unexpected image source")
        with urlopen(src, timeout=30) as response:
            data = response.read(1024 * 1024)
        require(hashlib.sha256(data).hexdigest() == digest, f"Changed sample {n}")
        with Image.open(BytesIO(data)) as crop:
            page.paste(crop, ((1450-crop.width)//2, 160+n*330-crop.height//2))
        labels.append(row["latex_formula"].removeprefix(r"\[").removesuffix(r"\]"))
    page.save(pdf, "PDF", resolution=160, quality=95)
    return labels


def canonical(expr):
    expr = re.sub(r"\\neq\b", r"\\ne", expr)
    expr = re.sub(r"\\[!,]|\s", "", expr)
    return re.sub(r"([_^])\{([a-zA-Z0-9])\}", r"\1\2", expr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    dest = args.output.resolve()
    dest.mkdir(parents=True)
    pdf = dest / "handwriting.pdf"
    labels = make_page(pdf)
    cli = ROOT / "target/debug" / ("pdf_agent_cli.exe" if os.name == "nt" else "pdf_agent_cli")
    model = Path(os.environ.get("PDF_AGENT_HANDWRITING_DIR") or
                 ROOT / ".pdf-agent-runtime/screen2tex-104m").resolve()
    require((model / "decoder.int8.onnx").is_file(), "Prepare the handwriting model first")
    for mode, path in [("standard", None), ("handwriting", model)]:
        text = convert(cli, pdf, dest / mode, 1, handwriting=path)
        actual = re.findall(r"\$\$\n(.*?)\n\$\$", text, re.S)
        require(len(actual) == len(labels), f"{mode}: detected {len(actual)}/{len(labels)}")
        matched = 0
        for idx, (expected, got) in enumerate(zip(labels, actual), 1):
            if canonical(expected) == canonical(got):
                matched += 1
            else:
                print(f"{mode} #{idx}: expected {expected!r}, got {got!r}")
        print(f"{mode}: {matched}/{len(labels)} normalized matches")
        require(matched >= (5 if path else 3), f"{mode}: recognition regression")


if __name__ == "__main__":
    main()
