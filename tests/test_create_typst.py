"""End-to-end tests for Typst PDF creation and create->read round-trips in Python."""

from __future__ import annotations

import asyncio
import concurrent.futures
import io
from types import MappingProxyType
from typing import TYPE_CHECKING

import pytest

import bolivar
import pdfplumber

if TYPE_CHECKING:
    from pathlib import Path


def test_compile_typst_with_inputs_data_and_virtual_files_roundtrip() -> None:
    source = """
#let d = json("data.json")
= Hello #sys.inputs.target
#for item in d.items [ - #item \\ ]
"""
    pdf = bolivar.compile_typst(
        source,
        inputs={"target": "Python"},
        data={"items": ["Alpha", "Beta"]},
        creator="bolivar-py-test",
    )
    assert pdf.startswith(b"%PDF-")

    text = bolivar.extract_text(pdf)
    assert "Hello Python" in text
    assert "Alpha" in text
    assert "Beta" in text


def test_compile_markdown_and_html_with_margins_and_paper_size() -> None:
    md_pdf = bolivar.compile_markdown(
        "# Python Markdown\n\n| Col1 | Col2 |\n|---|---|\n| A | 10 |\n",
        title="MD Report",
        paper="a4",
        margin=("18mm", "15mm", "18mm", "15mm"),
        system_fonts=False,
    )
    assert "Python Markdown" in bolivar.extract_text(md_pdf)

    html_pdf = bolivar.compile_html(
        "<h1>Python HTML</h1><p>Works with <strong>Typst</strong>.</p>",
        paper_size=(420.0, 595.0),
        margin={"top": "12mm", "bottom": "12mm"},
        system_fonts=False,
    )
    text = bolivar.extract_text(html_pdf)
    assert "Python HTML" in text
    assert "Typst" in text


def test_data_driven_template_and_pdfplumber_table_roundtrip() -> None:
    template = """
#let d = json("data.json")
#set page(paper: "a4", margin: 20mm)
= #d.title
#table(
  columns: (1fr, 1fr),
  stroke: 0.5pt,
  table.header[*Item*][*Price*],
  ..d.rows.flatten().map(c => [#c]),
)
#pagebreak()
== Page Two
"""
    compiler = bolivar.TypstCompiler(system_fonts=False)
    result = compiler.compile_typst(
        template,
        data={
            "title": "Invoice Header",
            "rows": [["Widget", "$42"], ["Gadget", "$99"]],
        },
    )
    assert result.page_count == 2

    # CompileResult.open() opens directly into bolivar.PDFDocument
    doc = result.open()
    assert doc.page_count() == 2

    with pdfplumber.open(io.BytesIO(result.pdf)) as pdf:
        assert len(pdf.pages) == 2
        assert "Invoice Header" in (pdf.pages[0].extract_text() or "")
        assert "Page Two" in (pdf.pages[1].extract_text() or "")
        tables = pdf.pages[0].extract_tables()
        assert tables
        flat = " ".join(cell or "" for table in tables for row in table for cell in row)
        assert "Widget" in flat
        assert "$99" in flat


def test_reusable_compiler_standards_determinism_and_file(tmp_path: Path) -> None:
    typ_file = tmp_path / "doc.typ"
    typ_file.write_text(
        '#set document(title: "Determinism")\n'
        '#set text(lang: "en")\n'
        "= One\n#pagebreak()\n= Two\n"
    )

    compiler = bolivar.TypstCompiler(system_fonts=False, embedded_fonts=True)
    r1 = compiler.compile_typst_file(
        typ_file,
        pdf_standards=["a-2b"],
        timestamp=1_700_000_000,
        ident="py-stable",
    )
    r2 = compiler.compile_typst_file(
        typ_file,
        pdf_standards=["a-2b"],
        timestamp=1_700_000_000,
        ident="py-stable",
    )
    assert r1.page_count == 2
    assert r1.pdf == r2.pdf

    p2 = compiler.compile_typst_file(typ_file, page_ranges="2")
    text = bolivar.extract_text(p2.pdf)
    assert "Two" in text
    assert "One" not in text
    with pytest.raises(ValueError, match="tagged"):
        compiler.compile_typst_file(typ_file, page_ranges="2", tagged=True)


def test_compile_error_carries_diagnostics() -> None:
    with pytest.raises(bolivar.CompileError) as exc_info:
        bolivar.compile_typst("= Ok\n#let x = undefined_var\n", system_fonts=False)

    diags = exc_info.value.diagnostics
    assert len(diags) >= 1
    first = diags[0]
    assert first.severity == "error"
    assert first.file == "main.typ"
    assert first.line == 2
    assert "unknown variable" in first.message


def test_compile_typst_async() -> None:
    async def run() -> tuple[bytes, bolivar.CompileResult]:
        raw = await bolivar.compile_typst_async(
            '= #json("data.json").msg',
            data={"msg": "Async Typst"},
            system_fonts=False,
        )
        compiler = bolivar.TypstCompiler(system_fonts=False)
        res = await compiler.compile_typst_async("= Compiler Async\nReused fonts.")
        return raw, res

    pdf, res = asyncio.run(run())
    assert "Async Typst" in bolivar.extract_text(pdf)
    assert res.page_count == 1
    assert "Compiler Async" in bolivar.extract_text(res.pdf)


def test_compile_typst_async_propagates_compile_error() -> None:
    async def run() -> bytes:
        return await bolivar.compile_typst_async(
            "#let z = missing_async_var\n",
            system_fonts=False,
        )

    with pytest.raises(bolivar.CompileError) as exc_info:
        asyncio.run(run())
    assert exc_info.value.diagnostics
    assert exc_info.value.diagnostics[0].line == 1


def test_python_idioms_mappings_buffers_caching_concurrency_and_validation() -> None:
    # MappingProxyType + bytearray/memoryview accepted; list[int] rejected
    proxy_inputs = MappingProxyType({"who": "Mapping"})
    proxy_files = MappingProxyType(
        {
            "a.txt": bytearray(b"from-bytearray"),
            "b.txt": memoryview(b"from-memoryview"),
        }
    )
    pdf = bolivar.compile_typst(
        '= #sys.inputs.who\n#read("a.txt") / #read("b.txt")',
        inputs=proxy_inputs,
        files=proxy_files,
        system_fonts=False,
    )
    txt = bolivar.extract_text(pdf)
    assert "Mapping" in txt
    assert "from-bytearray" in txt
    assert "from-memoryview" in txt

    with pytest.raises(TypeError):
        bolivar.compile_typst("= Hi", files={"bad.bin": [1, 2, 3]}, system_fonts=False)  # type: ignore[dict-item]

    # CompileError instantiated from Python always has fresh .diagnostics list
    manual = bolivar.CompileError("boom")
    assert manual.diagnostics == []
    assert bolivar.CompileError.__module__ == "bolivar._bolivar"
    manual.diagnostics.append(
        bolivar.CompileError("other").diagnostics  # type: ignore[arg-type]
    )
    assert bolivar.CompileError("clean").diagnostics == []

    # CompileResult.pdf caches the same bytes object
    compiler = bolivar.TypstCompiler(system_fonts=False)
    res = compiler.compile_typst("= Cached")
    assert res.pdf is res.pdf

    # PDF/A-2b succeeds without explicit timestamp
    pdfa = compiler.compile_typst(
        '#set document(title: "Archive")\n= Archived',
        pdf_standards=["a-2b"],
    )
    assert pdfa.page_count == 1

    # Eager validation raises ValueError
    with pytest.raises(ValueError):
        bolivar.compile_markdown(
            "# Bad", paper="a4", paper_size=(400.0, 600.0), system_fonts=False
        )
    with pytest.raises(ValueError):
        bolivar.compile_markdown("# Bad", font_size=0.0, system_fonts=False)
    with pytest.raises(ValueError):
        bolivar.compile_markdown("# Bad", margin="10bogus", system_fonts=False)
    with pytest.raises(TypeError, match="sequence of bytes-like"):
        bolivar.TypstCompiler(
            system_fonts=False,
            font_bytes=memoryview(b"not-a-sequence"),  # type: ignore[arg-type]
        )

    # `data` always mounts at `data.json`, even when keys end in `.json`,
    # and preserves non-ASCII UTF-8.
    json_key_res = compiler.compile_typst(
        '#let d = json("data.json")\n= #d.at("schema.json") / #d.label',
        data={"schema.json": "v2", "label": "café"},
    )
    json_key_txt = bolivar.extract_text(json_key_res.pdf)
    assert "v2" in json_key_txt
    assert "café" in json_key_txt

    # Concurrent threads compiling through one shared TypstCompiler
    def worker(i: int) -> str:
        out = compiler.compile_typst(
            '= #json("data.json").title',
            data={"title": f"Concurrent {i}"},
        )
        return bolivar.extract_text(out.pdf)

    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        results = list(pool.map(worker, range(16)))
    assert all(f"Concurrent {i}" in results[i] for i in range(16))
