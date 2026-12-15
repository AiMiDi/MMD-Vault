"""Fast pure-Python `.blend` embedded thumbnail (`TEST` block) extractor.

Supports:
- Uncompressed `.blend` files (`BLENDER...`)
- Gzip-compressed `.blend` files (`1f 8b`)
- Zstandard-compressed `.blend` files (`28 b5 2f fd`, including multi-frame seekable zstd)
- Legacy 32-bit/64-bit BHead headers (Blender 2.x / 3.x / 4.x)
- Large 64-bit BHead headers (Blender 5.0+ `BLENDER17-01v0500`)

Read-only: never modifies source `.blend` files.
Writes resized PNGs using Pillow when available, or a pure-Python stdlib PNG writer fallback.
"""

from __future__ import annotations

import gzip
import io
import os
import struct
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import BinaryIO, Literal, Optional, Tuple

try:
    from PIL import Image  # type: ignore

    HAS_PILLOW = True
except ImportError:
    Image = None  # type: ignore
    HAS_PILLOW = False

try:
    import zstandard  # type: ignore

    HAS_ZSTANDARD = True
except ImportError:
    zstandard = None  # type: ignore
    HAS_ZSTANDARD = False

GZIP_MAGIC = b"\x1f\x8b"
ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
BLENDER_MAGIC = b"BLENDER"

# Reasonable safety bounds to protect against malformed/corrupt headers
MAX_THUMB_DIM = 4096
MAX_TEST_BLOCK_BYTES = 64 * 1024 * 1024
MAX_SKIP_BLOCK_BYTES = 2 * 1024 * 1024 * 1024  # 2 GiB
MAX_BLOCKS_BEFORE_ABORT = 500_000

FitMode = Literal["contain", "cover", "native"]


@dataclass(frozen=True)
class BlendThumbData:
    """Raw extracted RGBA8888 thumbnail in top-to-bottom scanline order."""

    width: int
    height: int
    rgba: bytes
    blender_version: str
    compression: str


@dataclass(frozen=True)
class BlendThumbResult:
    """Result of extracting and saving a `.blend` embedded thumbnail."""

    ok: bool
    output_path: Optional[str] = None
    width: int = 0
    height: int = 0
    source_width: int = 0
    source_height: int = 0
    blender_version: str = ""
    compression: str = "none"
    used_pillow: bool = False
    error: Optional[str] = None


def _read_exact(stream: BinaryIO, n: int) -> bytes:
    """Read exactly `n` bytes from stream, returning fewer only on EOF."""
    if n <= 0:
        return b""
    chunks = []
    remaining = n
    while remaining > 0:
        chunk = stream.read(remaining)
        if not chunk:
            break
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def _skip_bytes(stream: BinaryIO, n: int) -> bool:
    """Advance stream by `n` bytes without allocating large buffers."""
    if n <= 0:
        return True
    # Only use seek on regular unbuffered/buffered file objects or BytesIO,
    # NOT on streaming decompressors that may not support forward seek reliably.
    if isinstance(stream, (io.BytesIO, io.BufferedReader, io.FileIO)):
        try:
            cur = stream.tell()
            stream.seek(n, io.SEEK_CUR)
            return stream.tell() == cur + n
        except (OSError, io.UnsupportedOperation):
            pass

    remaining = n
    chunk_size = 65536
    while remaining > 0:
        data = stream.read(min(chunk_size, remaining))
        if not data:
            return False
        remaining -= len(data)
    return True


def _detect_compression(magic4: bytes) -> str:
    if magic4.startswith(GZIP_MAGIC):
        return "gzip"
    if magic4 == ZSTD_MAGIC:
        return "zstd"
    return "none"


def _open_blend_stream(raw_stream: BinaryIO) -> Tuple[BinaryIO, str, Optional[object]]:
    """Wrap a seekable binary stream with transparent gzip/zstd decompression.

    Returns (decompressed_stream, compression_name, closer_handle).
    """
    magic4 = raw_stream.read(4)
    raw_stream.seek(0)
    compression = _detect_compression(magic4)

    if compression == "none":
        return raw_stream, "none", None

    if compression == "gzip":
        gz = gzip.GzipFile(fileobj=raw_stream, mode="rb")
        return gz, "gzip", gz

    if compression == "zstd":
        if not HAS_ZSTANDARD or zstandard is None:
            raise RuntimeError(
                "Zstandard-compressed .blend file requires the 'zstandard' Python package"
            )
        dctx = zstandard.ZstdDecompressor()
        try:
            reader = dctx.stream_reader(raw_stream, read_across_frames=True)
        except TypeError:
            reader = dctx.stream_reader(raw_stream)
        return reader, "zstd", reader

    return raw_stream, "none", None


def _parse_blend_header(stream: BinaryIO) -> Tuple[str, str, int, str]:
    """Parse `.blend` header (Blender 2.x/3.x/4.x standard and 5.0+ large header).

    Returns (endian_prefix, bhead_format, bhead_size, blender_version_str).
    """
    prefix = _read_exact(stream, 12)
    if len(prefix) < 12 or not prefix.startswith(BLENDER_MAGIC):
        raise ValueError("Not a valid .blend file (missing BLENDER magic header)")

    byte7 = prefix[7:8]

    # Standard 12-byte header (Blender 1.x - 4.x):
    # BLENDER [_| -] [v|V] [3-digit version]
    if byte7 in (b"_", b"-"):
        ptr_size = 4 if byte7 == b"_" else 8
        endian_byte = prefix[8:9]
        if endian_byte == b"v":
            endian = "<"
        elif endian_byte == b"V":
            endian = ">"
        else:
            raise ValueError(f"Unsupported .blend endian marker: {endian_byte!r}")

        version_str = prefix[9:12].decode("ascii", errors="replace")
        if ptr_size == 4:
            # code(4s), len(I), old(I), SDNAnr(i), nr(i) => 20 bytes
            bhead_fmt = f"{endian}4sIIii"
            bhead_size = 20
        else:
            # code(4s), len(I), old(Q), SDNAnr(i), nr(i) => 24 bytes
            bhead_fmt = f"{endian}4sIQii"
            bhead_size = 24
        return endian, bhead_fmt, bhead_size, version_str

    # Blender 5.0+ extended header:
    # BLENDER [2-digit header_size] [-] [2-digit format_version] [v|V] [4-digit version]
    # Example (17 bytes): b"BLENDER17-01v0500"
    size_bytes = prefix[7:9]
    if size_bytes.isdigit():
        header_size = int(size_bytes.decode("ascii"))
        if header_size < 17 or header_size > 64:
            raise ValueError(f"Unexpected extended .blend header size: {header_size}")
        rest = _read_exact(stream, header_size - 12)
        full_header = prefix + rest
        if len(full_header) < header_size:
            raise ValueError("Truncated extended .blend header")

        endian_byte = full_header[12:13]
        if endian_byte == b"v":
            endian = "<"
        elif endian_byte == b"V":
            endian = ">"
        else:
            raise ValueError(f"Unsupported extended .blend endian marker: {endian_byte!r}")

        version_str = full_header[13:header_size].decode("ascii", errors="replace")
        # LargeBHead8: code(4s), SDNAnr(I), old(Q), len(q), nr(q) => 32 bytes
        bhead_fmt = f"{endian}4sIQqq"
        bhead_size = 32
        return endian, bhead_fmt, bhead_size, version_str

    raise ValueError(f"Unrecognized .blend header format: {prefix!r}")


def _decode_test_payload(payload: bytes, endian: str) -> Optional[Tuple[int, int, bytes]]:
    """Decode Blender `TEST` block payload into (width, height, top_down_rgba_bytes)."""
    if not payload:
        return None

    # Fallback: if a custom tool wrote a raw PNG directly inside TEST
    if payload.startswith(PNG_MAGIC) and HAS_PILLOW and Image is not None:
        with Image.open(io.BytesIO(payload)) as im:
            rgba_im = im.convert("RGBA")
            return rgba_im.width, rgba_im.height, rgba_im.tobytes()

    if len(payload) < 8:
        return None

    width, height = struct.unpack(f"{endian}ii", payload[:8])
    if width <= 0 or height <= 0 or width > MAX_THUMB_DIM or height > MAX_THUMB_DIM:
        return None

    expected_bytes = width * height * 4
    pixel_data = payload[8 : 8 + expected_bytes]
    if len(pixel_data) < expected_bytes:
        return None

    # Blender stores TEST thumbnail scanlines bottom-to-top (OpenGL origin).
    # Flip vertically to standard top-to-bottom RGBA8888.
    row_stride = width * 4
    flipped_rows = [
        pixel_data[row * row_stride : (row + 1) * row_stride]
        for row in range(height - 1, -1, -1)
    ]
    return width, height, b"".join(flipped_rows)


def parse_blend_thumbnail_stream(raw_stream: BinaryIO) -> Optional[BlendThumbData]:
    """Read a seekable binary stream of a `.blend` file and extract its `TEST` thumbnail.

    Returns `BlendThumbData` if an embedded thumbnail exists, or `None` if no `TEST` block is found.
    """
    stream, compression, closer = _open_blend_stream(raw_stream)
    try:
        endian, bhead_fmt, bhead_size, version_str = _parse_blend_header(stream)
        is_large_bhead = bhead_size == 32
        bhead_struct = struct.Struct(bhead_fmt)

        for _ in range(MAX_BLOCKS_BEFORE_ABORT):
            raw_bhead = _read_exact(stream, bhead_size)
            if len(raw_bhead) < bhead_size:
                break

            if is_large_bhead:
                code, _sdna_nr, _old, block_len, _nr = bhead_struct.unpack(raw_bhead)
            else:
                code, block_len, _old, _sdna_nr, _nr = bhead_struct.unpack(raw_bhead)

            if block_len < 0 or block_len > MAX_SKIP_BLOCK_BYTES:
                break

            if code == b"TEST":
                if block_len > MAX_TEST_BLOCK_BYTES:
                    return None
                payload = _read_exact(stream, block_len)
                decoded = _decode_test_payload(payload, endian)
                if decoded is None:
                    return None
                width, height, rgba = decoded
                return BlendThumbData(
                    width=width,
                    height=height,
                    rgba=rgba,
                    blender_version=version_str,
                    compression=compression,
                )

            if code in (b"ENDB", b"DNA1"):
                break

            if block_len > 0:
                if not _skip_bytes(stream, block_len):
                    break

        return None
    finally:
        if closer is not None:
            try:
                closer.close()  # type: ignore[attr-defined]
            except Exception:
                pass


def parse_blend_thumbnail_bytes(data: bytes) -> Optional[BlendThumbData]:
    """Extract embedded thumbnail from in-memory `.blend` bytes (raw, gzip, or zstd)."""
    return parse_blend_thumbnail_stream(io.BytesIO(data))


def parse_blend_thumbnail_file(blend_path: str | os.PathLike[str]) -> Optional[BlendThumbData]:
    """Read-only extraction of embedded thumbnail from a `.blend` file on disk."""
    with open(blend_path, "rb") as f:
        return parse_blend_thumbnail_stream(f)


def _png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type)
    crc = zlib.crc32(data, crc) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)


def encode_rgba_to_png_pure_python(width: int, height: int, rgba: bytes) -> bytes:
    """Zero-dependency pure-Python RGBA8888 PNG encoder (stdlib struct + zlib only)."""
    if width <= 0 or height <= 0:
        raise ValueError("PNG dimensions must be positive")
    expected = width * height * 4
    if len(rgba) != expected:
        raise ValueError(f"Expected {expected} RGBA bytes, got {len(rgba)}")

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    row_stride = width * 4
    raw_scanlines = bytearray(height * (row_stride + 1))
    dst_pos = 0
    for y in range(height):
        raw_scanlines[dst_pos] = 0  # Filter type 0 (None)
        dst_pos += 1
        src_start = y * row_stride
        raw_scanlines[dst_pos : dst_pos + row_stride] = rgba[src_start : src_start + row_stride]
        dst_pos += row_stride

    compressed = zlib.compress(bytes(raw_scanlines), level=6)
    return (
        PNG_MAGIC
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", compressed)
        + _png_chunk(b"IEND", b"")
    )


def _resize_rgba_pure_python(
    src_w: int,
    src_h: int,
    rgba: bytes,
    dst_w: int,
    dst_h: int,
    fit: FitMode = "contain",
) -> Tuple[int, int, bytes]:
    """Pure-Python fallback resizer (nearest-neighbor fit) when Pillow is unavailable."""
    if fit == "native" or (src_w == dst_w and src_h == dst_h):
        return src_w, src_h, rgba

    if fit == "cover":
        scale = max(dst_w / src_w, dst_h / src_h)
        scaled_w = max(1, int(round(src_w * scale)))
        scaled_h = max(1, int(round(src_h * scale)))
        crop_x = (scaled_w - dst_w) // 2
        crop_y = (scaled_h - dst_h) // 2
        out = bytearray(dst_w * dst_h * 4)
        for y in range(dst_h):
            sy = min(src_h - 1, int((y + crop_y) / scale))
            sy_off = sy * src_w * 4
            dy_off = y * dst_w * 4
            for x in range(dst_w):
                sx = min(src_w - 1, int((x + crop_x) / scale))
                s_idx = sy_off + sx * 4
                d_idx = dy_off + x * 4
                out[d_idx : d_idx + 4] = rgba[s_idx : s_idx + 4]
        return dst_w, dst_h, bytes(out)

    # contain: center on transparent canvas
    scale = min(dst_w / src_w, dst_h / src_h)
    scaled_w = max(1, int(round(src_w * scale)))
    scaled_h = max(1, int(round(src_h * scale)))
    off_x = (dst_w - scaled_w) // 2
    off_y = (dst_h - scaled_h) // 2
    out = bytearray(dst_w * dst_h * 4)
    for y in range(scaled_h):
        sy = min(src_h - 1, int(y / scale))
        sy_off = sy * src_w * 4
        dy_off = (y + off_y) * dst_w * 4
        for x in range(scaled_w):
            sx = min(src_w - 1, int(x / scale))
            s_idx = sy_off + sx * 4
            d_idx = dy_off + (x + off_x) * 4
            out[d_idx : d_idx + 4] = rgba[s_idx : s_idx + 4]
    return dst_w, dst_h, bytes(out)


def save_rgba_thumbnail(
    rgba: bytes,
    src_w: int,
    src_h: int,
    out_path: str | os.PathLike[str],
    width: int = 512,
    height: int = 512,
    fit: FitMode = "contain",
    force_pure_python: bool = False,
) -> Tuple[int, int, bool]:
    """Resize and save RGBA bytes as a PNG at `out_path`.

    Returns (final_width, final_height, used_pillow).
    """
    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)

    if HAS_PILLOW and Image is not None and not force_pure_python:
        im = Image.frombytes("RGBA", (src_w, src_h), rgba)
        resized = resize_pil_image(im, width=width, height=height, fit=fit)
        resized.save(out, format="PNG", optimize=True)
        return resized.width, resized.height, True

    final_w, final_h, resized_rgba = _resize_rgba_pure_python(
        src_w, src_h, rgba, width, height, fit=fit
    )
    png_bytes = encode_rgba_to_png_pure_python(final_w, final_h, resized_rgba)
    out.write_bytes(png_bytes)
    return final_w, final_h, False


def resize_pil_image(
    im: "Image.Image",
    width: int = 512,
    height: int = 512,
    fit: FitMode = "contain",
) -> "Image.Image":
    """Resize a PIL Image into target dimensions using LANCZOS resampling."""
    assert Image is not None
    rgba_im = im.convert("RGBA")
    if fit == "native":
        return rgba_im

    src_w, src_h = rgba_im.size
    if src_w == width and src_h == height:
        return rgba_im

    resample = getattr(Image, "Resampling", Image).LANCZOS

    if fit == "cover":
        scale = max(width / src_w, height / src_h)
        new_w = max(1, int(round(src_w * scale)))
        new_h = max(1, int(round(src_h * scale)))
        scaled = rgba_im.resize((new_w, new_h), resample=resample)
        left = (new_w - width) // 2
        top = (new_h - height) // 2
        return scaled.crop((left, top, left + width, top + height))

    # contain: preserve aspect ratio, center on transparent RGBA canvas
    scale = min(width / src_w, height / src_h)
    new_w = max(1, int(round(src_w * scale)))
    new_h = max(1, int(round(src_h * scale)))
    scaled = rgba_im.resize((new_w, new_h), resample=resample)
    canvas = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    canvas.paste(scaled, ((width - new_w) // 2, (height - new_h) // 2), scaled)
    return canvas


def extract_blend_thumbnail(
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    width: int = 512,
    height: int = 512,
    fit: FitMode = "contain",
    force_pure_python: bool = False,
) -> BlendThumbResult:
    """High-level helper: extract `.blend` embedded thumbnail and write resized PNG to `out_path`."""
    try:
        thumb = parse_blend_thumbnail_file(blend_path)
    except Exception as exc:
        return BlendThumbResult(ok=False, error=str(exc))

    if thumb is None:
        return BlendThumbResult(
            ok=False,
            error="No embedded TEST thumbnail block found in .blend file",
        )

    try:
        final_w, final_h, used_pillow = save_rgba_thumbnail(
            thumb.rgba,
            thumb.width,
            thumb.height,
            out_path=out_path,
            width=width,
            height=height,
            fit=fit,
            force_pure_python=force_pure_python,
        )
        return BlendThumbResult(
            ok=True,
            output_path=str(Path(out_path).resolve()),
            width=final_w,
            height=final_h,
            source_width=thumb.width,
            source_height=thumb.height,
            blender_version=thumb.blender_version,
            compression=thumb.compression,
            used_pillow=used_pillow,
        )
    except Exception as exc:
        return BlendThumbResult(ok=False, error=f"Failed to save thumbnail PNG: {exc}")
