#!/usr/bin/env python3
"""
L3 Academic Paper Golden Corpus Evaluator for PDF_Agent_Rust.

Downloads public arXiv papers defined in `tests/corpus/manifest.json` into the
git-ignored `tests/corpus/pdfs/` folder, converts each paper with `pdf_agent_cli`,
and validates structural fidelity (page count, headings, GFM tables, exported PNG
figures, required keywords, and two-column reading order) plus speed metrics.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def download_pdf(url: str, dest: Path, retries: int = 3) -> None:
    if dest.exists() and dest.stat().st_size > 10_000:
        return
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(".pdf.part")
    last_err: Exception | None = None
    for attempt in range(1, retries + 1):
        try:
            req = urllib.request.Request(
                url,
                headers={"User-Agent": "PDF_Agent_Rust-CorpusEval/0.1 (+https://github.com/Vucius/PDF_Agent_Rust)"},
            )
            with urllib.request.urlopen(req, timeout=60) as resp:
                data = resp.read()
            if not data.startswith(b"%PDF-"):
                raise ValueError(f"Downloaded payload from {url} is not a valid PDF")
            tmp.write_bytes(data)
            tmp.replace(dest)
            return
        except Exception as exc:  # noqa: BLE001
            last_err = exc
            print(f"  [warn] attempt {attempt}/{retries} failed for {url}: {exc}", file=sys.stderr)
            time.sleep(2 * attempt)
    raise RuntimeError(f"Failed to download {url}: {last_err}")


def count_valid_pngs(assets_dir: Path) -> tuple[int, int]:
    if not assets_dir.exists():
        return 0, 0
    total = 0
    valid = 0
    for png in sorted(assets_dir.glob("*.png")):
        total += 1
        data = png.read_bytes()
        if len(data) >= 64 and data.startswith(PNG_MAGIC):
            valid += 1
    return total, valid


def evaluate_paper(
    cli_bin: Path,
    paper: dict,
    pdf_dir: Path,
    out_root: Path,
    ocr_mode: str,
) -> dict:
    paper_id = paper["id"]
    pdf_path = pdf_dir / f"{paper_id}.pdf"
    paper_out_dir = out_root / paper_id
    paper_out_dir.mkdir(parents=True, exist_ok=True)
    md_path = paper_out_dir / f"{paper_id}.md"

    print(f"\n==> [{paper_id}] {paper['title']}")
    download_pdf(paper["url"], pdf_path)

    # Clear stale exported figures from previous runs
    assets_dir = paper_out_dir / "assets"
    if assets_dir.exists():
        for f in assets_dir.glob("*.png"):
            f.unlink()

    t0 = time.perf_counter()
    proc = subprocess.run(
        [
            str(cli_bin),
            "--input",
            str(pdf_path),
            "--output",
            str(md_path),
            "--ocr-mode",
            ocr_mode,
            "--format",
            "markdown",
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    elapsed = time.perf_counter() - t0

    failures: list[str] = []
    if proc.returncode != 0:
        failures.append(f"CLI exited with {proc.returncode}: {proc.stderr.strip()[:300]}")
        return {
            "id": paper_id,
            "title": paper["title"],
            "passed": False,
            "elapsed_s": elapsed,
            "pages": 0,
            "headings": 0,
            "tables": 0,
            "figures": 0,
            "failures": failures,
        }

    md = md_path.read_text(encoding="utf-8", errors="replace")
    pages = len(re.findall(r"^<!-- Page \d+ -->", md, flags=re.MULTILINE))
    headings = len(re.findall(r"^#{1,3} \S+", md, flags=re.MULTILINE))
    tables = len(re.findall(r"^\|(?:\s*:?---+:?\s*\|)+", md, flags=re.MULTILINE))
    total_pngs, valid_pngs = count_valid_pngs(assets_dir)

    if pages < paper.get("min_pages", 1):
        failures.append(f"pages={pages} < min_pages={paper.get('min_pages')}")
    if headings < paper.get("min_headings", 1):
        failures.append(f"headings={headings} < min_headings={paper.get('min_headings')}")
    if tables < paper.get("min_tables", 0):
        failures.append(f"tables={tables} < min_tables={paper.get('min_tables')}")
    if valid_pngs < paper.get("min_figures", 0):
        failures.append(
            f"valid_png_figures={valid_pngs} (total={total_pngs}) < min_figures={paper.get('min_figures')}"
        )

    md_lower = md.lower()
    for kw in paper.get("required_keywords", []):
        if kw.lower() not in md_lower:
            failures.append(f"missing keyword: {kw!r}")

    for first, second in paper.get("reading_order_pairs", []):
        p1 = md_lower.find(first.lower())
        p2 = md_lower.find(second.lower())
        if p1 == -1 or p2 == -1:
            failures.append(f"reading-order anchor missing: ({first!r} -> {second!r})")
        elif p1 >= p2:
            failures.append(f"reading-order inverted: {first!r} (pos {p1}) >= {second!r} (pos {p2})")

    return {
        "id": paper_id,
        "title": paper["title"],
        "passed": len(failures) == 0,
        "elapsed_s": elapsed,
        "pages": pages,
        "headings": headings,
        "tables": tables,
        "figures": valid_pngs,
        "md_bytes": len(md.encode("utf-8")),
        "failures": failures,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Evaluate PDF_Agent_Rust on real arXiv academic papers")
    parser.add_argument("--tier", choices=["quick", "full"], default="quick")
    parser.add_argument("--ocr-mode", default="auto")
    parser.add_argument("--cli", type=Path, default=None, help="Path to pdf_agent_cli binary")
    parser.add_argument("--paper", action="append", default=None, help="Run only specific paper id(s)")
    parser.add_argument("--soft", action="store_true", help="Report findings without failing exit code")
    args = parser.parse_args()

    root = repo_root()
    manifest_path = root / "tests" / "corpus" / "manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))

    cli_bin = args.cli
    if cli_bin is None:
        exe = "pdf_agent_cli.exe" if os.name == "nt" else "pdf_agent_cli"
        cli_bin = root / "target" / "release" / exe
    if not cli_bin.exists():
        print(f"ERROR: CLI binary not found at {cli_bin}. Build with `cargo build --release -p pdf_agent_cli`.", file=sys.stderr)
        return 2

    papers = manifest["papers"]
    if args.paper:
        wanted = set(args.paper)
        papers = [p for p in papers if p["id"] in wanted]
    elif args.tier == "quick":
        papers = [p for p in papers if p.get("tier") == "quick"]

    pdf_dir = root / "tests" / "corpus" / "pdfs"
    out_root = root / "tests" / "corpus" / "out"
    out_root.mkdir(parents=True, exist_ok=True)

    results = [evaluate_paper(cli_bin, p, pdf_dir, out_root, args.ocr_mode) for p in papers]

    lines = [
        "# L3 Academic Paper Golden Corpus Evaluation Report",
        "",
        f"- **Tier**: `{args.tier}` · **OCR Mode**: `{args.ocr_mode}`",
        "",
        "| Paper | Pages | Time | s/Page | Headings | GFM Tables | Cropped PNGs | Status |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |",
    ]
    all_passed = True
    for r in results:
        status = "PASS" if r["passed"] else f"FAIL ({len(r['failures'])})"
        if not r["passed"]:
            all_passed = False
        per_page = r["elapsed_s"] / max(r["pages"], 1)
        lines.append(
            f"| `{r['id']}` ({r['title']}) | {r['pages']} | {r['elapsed_s']:.2f}s | {per_page:.2f}s | {r['headings']} | {r['tables']} | {r['figures']} | {status} |"
        )

    lines.append("")
    for r in results:
        if r["failures"]:
            lines.append(f"### Diagnostics for `{r['id']}`")
            for f in r["failures"]:
                lines.append(f"- {f}")
            lines.append("")

    report = "\n".join(lines) + "\n"
    report_path = out_root / "report.md"
    report_path.write_text(report, encoding="utf-8")
    print("\n" + report)

    summary_file = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_file:
        with open(summary_file, "a", encoding="utf-8") as sf:
            sf.write(report)

    if not all_passed and not args.soft:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
