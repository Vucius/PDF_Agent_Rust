"""Compare both local OCR modes on the first six CROHME2019 test samples and check 18 more.

This optional test requires Pillow, a prepared local runtime, and access to
the public Hugging Face dataset viewer. No document or output is uploaded.
"""
import argparse
from difflib import SequenceMatcher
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
    "e2efb05855a69aff0348296750c7705feaceb59bb2dfd8c20422eeaf751bac71",
    "cb70e025287e2c2573944bba8c50b896c8ab2951c3d7e2b09181f92514ef6381",
    "675f39760d311fbbf3926a5868da5a4df3427252e54572baa2b90c219871ed50",
    "d3bf4b3fa13d27196355c64fefe47da284d2ca7b51c3a2498ca73b48b1435c00",
    "d3928458523c7a26acda51daab676053a6741878f515f64bd4c4e79edb930267",
    "aa38d205335334c826d13c9501d77b404418a8501d56cda598bd557726d3eb0f",
    "5946c6002976f7706d43cac137c117963a7affd3844bf1cfe8dce25bb2c4596e",
    "d88e33c44074bbce88e19a820ede96a6b7330527148a58d6638e55fc90a047c6",
    "f8175d809a7a636285fdf3c5d8ca8bab8dfcb473de4239969cbef3701b8fe91c",
    "cf1f3c206700c4c7c81437c134e31063c98c2195d840cbde30eb4715087b6d11",
    "85a20e41537a355f7c485aeb3a1ba1985c98f716c29906cb7caada9ab812238e",
    "5e7490fa648641f35483e6c7b2fc5e4fae5419b1f1abeb1cb0a10bed18bf4481",
    "3ac4cce725282f43d7bf400cda60f4aa7a96458ac257134936df22271d8aece6",
    "6460cb701a6df2b75088f668c64c6ad3342fcb583e5f48517c0639209fe80acf",
    "588f1de7a074cd492a337cb40c03896623f651fd426b89f103b8b3510dd00990",
    "94f82c6c9508f6d82b91180412b4111039193ad2a19fc28ed613ba5d9db3d458",
    "225aba853e0df8480fd70e527832055291542dea235c34ae566d54a6e65019af",
    "e64a7e0510090b1074002171960d684d06078615972f0635ed23a4583fa232a0",
]


def make_pages(pdf, rows, start, end):
    pages = []
    labels = []
    for n in range(start, end):
        if n % 6 == 0:
            pages.append(Image.new("RGB", (1450, 2050), "white"))
        digest = DIGESTS[n]
        row = rows[n]["row"]
        src = row["image"]["src"]
        url = urlsplit(src)
        require(url.scheme == "https" and url.hostname == "datasets-server.huggingface.co",
                "Unexpected image source")
        with urlopen(src, timeout=30) as response:
            data = response.read(1024 * 1024)
        require(hashlib.sha256(data).hexdigest() == digest, f"Changed sample {n}")
        with Image.open(BytesIO(data)) as crop:
            pages[-1].paste(crop, ((1450-crop.width)//2, 160+(n%6)*330-crop.height//2))
        labels.append(row["latex_formula"].removeprefix(r"\[").removesuffix(r"\]"))
    pages[0].save(pdf, "PDF", resolution=160, quality=95, save_all=True, append_images=pages[1:])
    return labels


def canonical(expr):
    expr = re.sub(r"\\geq\b", r"\\ge", expr)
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
    with urlopen(URL, timeout=30) as response:
        rows = json.load(response)["rows"]
    labels = make_pages(pdf, rows, 0, 6)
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
        require(matched >= (6 if path else 3), f"{mode}: recognition regression")


    for start, end, filename, minimum in [(6, 18, "more_symbols", 12), (18, 24, "holdout", 5)]:
        pdf = dest / (filename + ".pdf")
        labels = make_pages(pdf, rows, start, end)
        text = convert(cli, pdf, dest / "handwriting", (end-start)//6, handwriting=model)
        actual = re.findall(r"\$\$\n(.*?)\n\$\$", text, re.S)
        # A missed region must not shift every subsequent comparison.
        expected = list(map(canonical, labels))
        predictions = list(map(canonical, actual))
        alignment = SequenceMatcher(None, expected, predictions, autojunk=False)
        matches = sum(m.size for m in alignment.get_matching_blocks())
        for tag, a, b, c, d in alignment.get_opcodes():
            if tag != "equal":
                print(f"{filename} at sample {start+a+1}: expected {labels[a:b]!r}, got {actual[c:d]!r}")
        print(f"{filename}: {matches}/{len(labels)} normalized matches")
        require(matches >= minimum and len(actual) <= len(labels),
                f"{filename}: handwritten symbol regression")


if __name__ == "__main__":
    main()
