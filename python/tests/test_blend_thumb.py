"""Unit and read-only integration tests for `blend_thumb.py`."""

from __future__ import annotations

import gzip
import io
import struct
from pathlib import Path

import pytest

from model_vault_worker.blend_thumb import (
    HAS_PILLOW,
    HAS_ZSTANDARD,
    encode_rgba_to_png_pure_python,
    extract_blend_thumbnail,
    parse_blend_thumbnail_bytes,
    parse_blend_thumbnail_file,
)

if HAS_PILLOW:
    from PIL import Image  # type: ignore

if HAS_ZSTANDARD:
    import zstandard  # type: ignore

REAL_BLEND_53 = Path(r"f:\blender\睡衣皮肤版\04_头饰与发型\04_安克雷奇头饰草模.blend")
REAL_BLEND_40 = Path(r"f:\blender\纳西莫夫睡衣\fbx_char_naximofu_mod.blend")


def _make_bottom_up_rgba(width: int, height: int) -> bytes:
    """Create synthetic bottom-up RGBA where bottom row (row 0 in file) is RED
    and top row (row height-1 in file) is BLUE.
    After vertical flip to top-down PNG: top row MUST be BLUE and bottom row MUST be RED.
    """
    rows = []
    for y in range(height):
        if y == 0:
            pixel = bytes([255, 0, 0, 255])  # bottom row in Blender TEST -> bottom of final PNG
        elif y == height - 1:
            pixel = bytes([0, 0, 255, 255])  # top row in Blender TEST -> top of final PNG
        else:
            pixel = bytes([0, 200, 100, 255])
        rows.append(pixel * width)
    return b"".join(rows)


def _pack_block(
    code: bytes,
    payload: bytes,
    *,
    format_v1: bool = False,
    ptr_size: int = 8,
    endian: str = "<",
) -> bytes:
    if format_v1:
        # LargeBHead8: code(4s), sdna(I), old(Q), len(q), nr(q)
        hdr = struct.pack(f"{endian}4sIQqq", code, 0, 0, len(payload), 1)
    elif ptr_size == 8:
        hdr = struct.pack(f"{endian}4sIQii", code, len(payload), 0, 0, 1)
    else:
        hdr = struct.pack(f"{endian}4sIIii", code, len(payload), 0, 0, 1)
    return hdr + payload


def _build_synthetic_blend(
    *,
    width: int = 16,
    height: int = 8,
    include_test: bool = True,
    format_v1: bool = False,
    ptr_size: int = 8,
    endian: str = "<",
    compression: str = "none",
    multi_frame_zstd: bool = False,
) -> bytes:
    if format_v1:
        endian_char = b"v" if endian == "<" else b"V"
        header = b"BLENDER17-01" + endian_char + b"0503"
    else:
        ptr_char = b"-" if ptr_size == 8 else b"_"
        endian_char = b"v" if endian == "<" else b"V"
        header = b"BLENDER" + ptr_char + endian_char + b"400"

    chunks = [header]
    # Add a REND block before TEST (just like real Blender files)
    chunks.append(
        _pack_block(b"REND", b"\x00" * 72, format_v1=format_v1, ptr_size=ptr_size, endian=endian)
    )

    if include_test:
        rgba_bottom_up = _make_bottom_up_rgba(width, height)
        test_payload = struct.pack(f"{endian}ii", width, height) + rgba_bottom_up
        chunks.append(
            _pack_block(
                b"TEST", test_payload, format_v1=format_v1, ptr_size=ptr_size, endian=endian
            )
        )

    chunks.append(
        _pack_block(b"DATA", b"\xab" * 64, format_v1=format_v1, ptr_size=ptr_size, endian=endian)
    )
    chunks.append(
        _pack_block(b"ENDB", b"", format_v1=format_v1, ptr_size=ptr_size, endian=endian)
    )
    raw = b"".join(chunks)

    if compression == "none":
        return raw
    if compression == "gzip":
        return gzip.compress(raw)
    if compression == "zstd":
        assert HAS_ZSTANDARD
        cctx = zstandard.ZstdCompressor()
        if multi_frame_zstd:
            mid = max(24, len(raw) // 2)
            return cctx.compress(raw[:mid]) + cctx.compress(raw[mid:])
        return cctx.compress(raw)
    raise ValueError(compression)


@pytest.mark.parametrize(
    "kwargs,expected_ver,expected_comp",
    [
        ({"format_v1": False, "ptr_size": 8, "endian": "<", "compression": "none"}, "400", "none"),
        ({"format_v1": False, "ptr_size": 4, "endian": "<", "compression": "none"}, "400", "none"),
        ({"format_v1": False, "ptr_size": 8, "endian": ">", "compression": "none"}, "400", "none"),
        ({"format_v1": False, "ptr_size": 8, "endian": "<", "compression": "gzip"}, "400", "gzip"),
        ({"format_v1": True, "ptr_size": 8, "endian": "<", "compression": "none"}, "0503", "none"),
        ({"format_v1": True, "ptr_size": 8, "endian": "<", "compression": "gzip"}, "0503", "gzip"),
    ],
)
def test_parse_synthetic_blend_variants(kwargs, expected_ver, expected_comp):
    blob = _build_synthetic_blend(width=12, height=6, **kwargs)
    thumb = parse_blend_thumbnail_bytes(blob)
    assert thumb is not None
    assert thumb.width == 12
    assert thumb.height == 6
    assert thumb.blender_version == expected_ver
    assert thumb.compression == expected_comp
    assert len(thumb.rgba) == 12 * 6 * 4

    # Verify vertical flip: top-left pixel must be BLUE, bottom-left pixel must be RED
    top_left = thumb.rgba[0:4]
    bottom_left = thumb.rgba[(6 - 1) * 12 * 4 : (6 - 1) * 12 * 4 + 4]
    assert top_left == bytes([0, 0, 255, 255])
    assert bottom_left == bytes([255, 0, 0, 255])


@pytest.mark.skipif(not HAS_ZSTANDARD, reason="zstandard not installed")
@pytest.mark.parametrize("format_v1", [False, True])
@pytest.mark.parametrize("multi_frame", [False, True])
def test_parse_synthetic_zstd_blend(format_v1, multi_frame):
    blob = _build_synthetic_blend(
        width=16,
        height=16,
        format_v1=format_v1,
        compression="zstd",
        multi_frame_zstd=multi_frame,
    )
    thumb = parse_blend_thumbnail_bytes(blob)
    assert thumb is not None
    assert thumb.width == 16
    assert thumb.height == 16
    assert thumb.compression == "zstd"
    assert thumb.rgba[0:4] == bytes([0, 0, 255, 255])


def test_blend_without_test_block_returns_none(tmp_path: Path):
    blend_file = tmp_path / "no_thumb.blend"
    blend_file.write_bytes(_build_synthetic_blend(include_test=False))
    assert parse_blend_thumbnail_file(blend_file) is None

    res = extract_blend_thumbnail(blend_file, tmp_path / "out.png")
    assert res.ok is False
    assert res.error and "TEST" in res.error


def test_invalid_magic_fails_gracefully(tmp_path: Path):
    bad_file = tmp_path / "not_a_blend.blend"
    bad_file.write_bytes(b"NOT_A_BLENDER_FILE_123456")
    res = extract_blend_thumbnail(bad_file, tmp_path / "out.png")
    assert res.ok is False
    assert res.error is not None


def test_extract_and_pure_python_png_fallback(tmp_path: Path):
    blend_file = tmp_path / "sample.blend"
    blend_file.write_bytes(_build_synthetic_blend(width=16, height=8, format_v1=True))

    out_pure = tmp_path / "pure.png"
    res_pure = extract_blend_thumbnail(
        blend_file, out_pure, width=64, height=64, fit="contain", force_pure_python=True
    )
    assert res_pure.ok is True
    assert res_pure.used_pillow is False
    assert res_pure.width == 64
    assert res_pure.height == 64
    assert out_pure.is_file()
    raw_png = out_pure.read_bytes()
    assert raw_png.startswith(b"\x89PNG\r\n\x1a\n")

    if HAS_PILLOW:
        with Image.open(io.BytesIO(raw_png)) as im:
            assert im.size == (64, 64)
            assert im.mode == "RGBA"

        out_cover = tmp_path / "pillow_cover.png"
        res_cover = extract_blend_thumbnail(
            blend_file, out_cover, width=128, height=128, fit="cover"
        )
        assert res_cover.ok is True
        assert res_cover.used_pillow is True
        with Image.open(out_cover) as im:
            assert im.size == (128, 128)


def test_pure_python_png_encoder_roundtrip():
    rgba = bytes([10, 20, 30, 255, 200, 100, 50, 128])
    png = encode_rgba_to_png_pure_python(2, 1, rgba)
    assert png.startswith(b"\x89PNG\r\n\x1a\n")
    if HAS_PILLOW:
        with Image.open(io.BytesIO(png)) as im:
            assert im.size == (2, 1)
            assert im.tobytes() == rgba


@pytest.mark.skipif(
    not REAL_BLEND_53.is_file() or not HAS_ZSTANDARD,
    reason="Real Blender 5.3 .blend fixture not present",
)
def test_real_blend_53_readonly_extraction(tmp_path: Path):
    stat_before = REAL_BLEND_53.stat()
    out_png = tmp_path / "anchorage_b53.png"
    res = extract_blend_thumbnail(REAL_BLEND_53, out_png, width=256, height=256)
    stat_after = REAL_BLEND_53.stat()

    # Strictly read-only guarantee
    assert stat_before.st_size == stat_after.st_size
    assert stat_before.st_mtime_ns == stat_after.st_mtime_ns

    assert res.ok is True
    assert res.compression == "zstd"
    assert res.blender_version == "0503"
    assert res.width == 256
    assert res.height == 256
    assert out_png.is_file() and out_png.stat().st_size > 100


@pytest.mark.skipif(
    not REAL_BLEND_40.is_file() or not HAS_ZSTANDARD,
    reason="Real Blender 4.0 .blend fixture not present",
)
def test_real_blend_40_readonly_extraction(tmp_path: Path):
    stat_before = REAL_BLEND_40.stat()
    out_png = tmp_path / "nakhimov_b40.png"
    res = extract_blend_thumbnail(REAL_BLEND_40, out_png, width=256, height=256)
    stat_after = REAL_BLEND_40.stat()

    assert stat_before.st_size == stat_after.st_size
    assert stat_before.st_mtime_ns == stat_after.st_mtime_ns

    assert res.ok is True
    assert res.compression == "zstd"
    assert res.blender_version == "400"
    assert res.width == 256
    assert res.height == 256
    assert out_png.is_file() and out_png.stat().st_size > 100
