"""Smart Thumbnail Pipeline, Blender M4/M6/M7/M8 Worker & MCP CLI (`python -m model_vault_worker`).

Subcommands:
- `thumb`: Extract/find/render a variant thumbnail PNG and emit structured JSON to stdout.
- `texture-info`: Inspect image dimensions, format, mode, and file size as JSON.
- `index-blend`: Read-only Blender background indexing of collections, meshes, shape keys & deps (M4).
- `export-glb`: Read-only Blender background export of display-only `.glb` preview (M6).
- `extract-blend-part`: Extract object(s) + armature + deps into isolated `.blend` + Pass-2 verify (M7).
- `assemble-blend`: Assemble base `.blend` + part `.blend`s into new `.blend` + Pass-2 verify (M8).
- `health`: Report Python, Pillow, Zstandard, MCP SDK, and Blender availability as JSON.
- `mcp`: Launch the stdio MCP server targeting the local Model Manager HTTP API.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import platform
import re
import shutil
import struct
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

from . import __version__
from .blend_thumb import (
    HAS_PILLOW,
    HAS_ZSTANDARD,
    Image,
    extract_blend_thumbnail,
    resize_pil_image,
)
from .blender_render import (
    find_blender_executable,
    get_blender_version,
    render_blend_thumbnail,
)

IMAGE_EXTENSIONS = {".png", ".jpg", ".jpeg", ".webp", ".bmp"}

IGNORED_SUBDIRS = {
    "tex",
    "textures",
    "texture",
    "tex_local",
    "cel",
    "pbr",
    "pbr_4k",
    "ucupaint_图层",
    "印花分片",
    "06_贴图",
    "04_贴图与单品",
    "maps",
    "map",
    "materials",
    "material",
    "mat",
    "savepoints",
    ".savepoints",
    "backup",
    "backups",
    "autosave",
    "换底工具",
    "制作记录",
    "08_制作记录",
    "19_pmx制作",
    "21_pmx制作",
    "20_整套复查",
    ".git",
    "__pycache__",
    "node_modules",
    "vmd",
    "motion",
    "motions",
    "toon",
    "spa",
    "sph",
}

PREVIEW_SUBDIRS = {
    "preview",
    "previews",
    "render",
    "renders",
    "thumb",
    "thumbs",
    "thumbnail",
    "thumbnails",
    "showcase",
    "cover",
    "gallery",
    "check",
    "预览",
    "验证",
    "三视图",
    "渲染",
    "效果图",
    "封面",
    "展示",
}

POSITIVE_PREVIEW_KEYWORDS = (
    "preview",
    "render",
    "thumb",
    "thumbnail",
    "cover",
    "showcase",
    "turntable",
    "final",
    "snapshot",
    "screenshot",
    "portrait",
    "预览",
    "验证",
    "三视图",
    "试穿",
    "对比",
    "渲染",
    "封面",
    "展示",
    "效果",
    "成品",
    "截图",
)

# Negative keywords identifying UV/albedo/PBR/MMD texture sheets (should NOT be picked as preview)
TEXTURE_SHEET_TOKENS = {
    "albedo",
    "basecolor",
    "base",
    "color",
    "col",
    "diffuse",
    "diff",
    "normal",
    "nrm",
    "norm",
    "nm",
    "ilm",
    "ramp",
    "roughness",
    "rough",
    "metallic",
    "metal",
    "specular",
    "spec",
    "ao",
    "ambient",
    "occlusion",
    "emissive",
    "emission",
    "opacity",
    "alpha",
    "mask",
    "uv",
    "uvmap",
    "lightmap",
    "shadow",
    "toon",
    "spa",
    "sph",
    "matcap",
    "bump",
    "height",
    "disp",
    "displacement",
    "sss",
    "subsurface",
    "tex",
    "texture",
    "map",
    "skin",
    "face",
    "eye",
    "eyes",
    "eyelash",
    "brow",
    "hair",
    "cloth",
    "clothes",
    "body",
    "dress",
    "skirt",
    "shirt",
    "shoe",
    "shoes",
    "boot",
    "boots",
    "stocking",
    "stockings",
    "sock",
    "socks",
    "glove",
    "gloves",
    "ribbon",
    "lace",
    "metalness",
    "smoothness",
    "orm",
    "arm",
    "mrao",
}

TEXTURE_SHEET_SUBSTRINGS = (
    "base_color",
    "basecolor",
    "normal_map",
    "normalmap",
    "uv_map",
    "uvmap",
    "_nm",
    "_ilm",
    "_ramp",
    "lightmap",
    "roughness",
    "metallic",
    "occlusion",
    "albedo",
    "diffuse",
    "specular",
    "emissive",
    "贴图",
    "法线",
    "高光",
    "遮罩",
    "糙度",
    "金属",
    "皮肤",
    "眼睛",
    "头发",
    "衣服",
    "鞋",
    "袜",
    "材质",
)

POWER_OF_TWO_TEX_DIMS = {256, 512, 1024, 2048, 4096, 8192}


def _configure_utf8_stdio() -> None:
    """Force UTF-8 stdout/stderr on Windows so CJK file paths never corrupt JSON."""
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except Exception:
                pass


def _tokenize_stem(stem: str) -> List[str]:
    # Split on underscores, dashes, spaces, dots, and camelCase boundaries
    spaced = re.sub(r"([a-z])([A-Z])", r"\1_\2", stem)
    return [tok.lower() for tok in re.split(r"[^a-zA-Z0-9\u4e00-\u9fff]+", spaced) if tok]


def _is_power_of_two_texture_size(width: int, height: int) -> bool:
    if width <= 0 or height <= 0:
        return False
    return width in POWER_OF_TWO_TEX_DIMS and height in POWER_OF_TWO_TEX_DIMS


def _probe_image_pure_python(path: Path) -> Tuple[int, int, str, str]:
    """Minimal fallback header parser for PNG, JPEG, BMP, TGA, DDS without Pillow."""
    with open(path, "rb") as f:
        head = f.read(128)

    # PNG
    if len(head) >= 24 and head[:8] == b"\x89PNG\r\n\x1a\n" and head[12:16] == b"IHDR":
        w, h = struct.unpack(">II", head[16:24])
        color_type = head[25] if len(head) > 25 else 6
        mode_map = {0: "L", 2: "RGB", 3: "P", 4: "LA", 6: "RGBA"}
        return w, h, "PNG", mode_map.get(color_type, "RGBA")

    # BMP
    if len(head) >= 26 and head[:2] == b"BM":
        w, h = struct.unpack("<ii", head[18:26])
        bpp = struct.unpack("<H", head[28:30])[0] if len(head) >= 30 else 24
        mode = "RGBA" if bpp == 32 else ("RGB" if bpp == 24 else "P")
        return abs(w), abs(h), "BMP", mode

    # DDS
    if len(head) >= 20 and head[:4] == b"DDS ":
        h, w = struct.unpack("<II", head[12:20])
        return w, h, "DDS", "RGBA"

    # JPEG
    if len(head) >= 2 and head[:2] == b"\xff\xd8":
        with open(path, "rb") as f:
            f.seek(2)
            while True:
                marker_start = f.read(1)
                if not marker_start:
                    break
                if marker_start != b"\xff":
                    continue
                marker = f.read(1)
                while marker == b"\xff":
                    marker = f.read(1)
                if not marker or marker in (b"\xd8", b"\xd9"):
                    break
                seg_len_b = f.read(2)
                if len(seg_len_b) < 2:
                    break
                seg_len = struct.unpack(">H", seg_len_b)[0]
                # SOF0..SOF3, SOF5..SOF7, SOF9..SOF11, SOF13..SOF15
                if marker[0] in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                    sof = f.read(6)
                    if len(sof) >= 6:
                        h, w = struct.unpack(">HH", sof[1:5])
                        comps = sof[5]
                        mode = "RGB" if comps == 3 else ("L" if comps == 1 else "CMYK")
                        return w, h, "JPEG", mode
                    break
                f.seek(max(0, seg_len - 2), os.SEEK_CUR)
        return 0, 0, "JPEG", "UNKNOWN"

    # TGA (heuristic by suffix)
    if path.suffix.lower() == ".tga" and len(head) >= 18:
        w, h = struct.unpack("<HH", head[12:16])
        bpp = head[16]
        mode = "RGBA" if bpp == 32 else ("RGB" if bpp == 24 else "L")
        return w, h, "TGA", mode

    return 0, 0, path.suffix.lstrip(".").upper() or "UNKNOWN", "UNKNOWN"


def get_texture_info(img_path: str | os.PathLike[str]) -> Dict[str, Any]:
    """Read image metadata without mutating the file."""
    path = Path(img_path)
    if not path.is_file():
        return {
            "ok": False,
            "path": str(path),
            "error": f"Image file not found: {path}",
        }

    file_size = path.stat().st_size

    if HAS_PILLOW and Image is not None:
        try:
            with Image.open(path) as im:
                return {
                    "ok": True,
                    "path": str(path.resolve()),
                    "width": int(im.width),
                    "height": int(im.height),
                    "format": str(im.format or path.suffix.lstrip(".").upper() or "UNKNOWN"),
                    "mode": str(im.mode),
                    "fileSize": int(file_size),
                }
        except Exception as exc:
            # Fall back to header probing if Pillow failed (e.g. exotic DDS)
            w, h, fmt, mode = _probe_image_pure_python(path)
            if w > 0 and h > 0:
                return {
                    "ok": True,
                    "path": str(path.resolve()),
                    "width": int(w),
                    "height": int(h),
                    "format": fmt,
                    "mode": mode,
                    "fileSize": int(file_size),
                }
            return {
                "ok": False,
                "path": str(path.resolve()),
                "fileSize": int(file_size),
                "error": f"Unable to decode image metadata: {exc}",
            }

    w, h, fmt, mode = _probe_image_pure_python(path)
    if w == 0 and h == 0:
        return {
            "ok": False,
            "path": str(path.resolve()),
            "fileSize": int(file_size),
            "error": "Unable to determine image dimensions (Pillow not installed)",
        }
    return {
        "ok": True,
        "path": str(path.resolve()),
        "width": int(w),
        "height": int(h),
        "format": fmt,
        "mode": mode,
        "fileSize": int(file_size),
    }


def _score_preview_candidate(img_path: Path, in_preview_subdir: bool) -> Optional[int]:
    """Return a positive preference score if `img_path` looks like a preview/render, else None."""
    stem_lower = img_path.stem.lower()
    tokens = set(_tokenize_stem(img_path.stem))

    has_positive = any(kw in stem_lower for kw in POSITIVE_PREVIEW_KEYWORDS)
    has_negative = bool(tokens & TEXTURE_SHEET_TOKENS) or any(
        sub in stem_lower for sub in TEXTURE_SHEET_SUBSTRINGS
    )

    # Explicit texture sheets are always rejected unless they ALSO clearly say preview/render/cover
    if has_negative and not has_positive:
        return None

    info = get_texture_info(img_path)
    if not info.get("ok"):
        return None

    w = int(info.get("width", 0))
    h = int(info.get("height", 0))
    if w < 64 or h < 64:
        return None

    # Power-of-two texture dimensions without an explicit preview/render keyword are almost always
    # UV/albedo/PBR texture sheets in 3D character folders.
    if not has_positive and not in_preview_subdir and _is_power_of_two_texture_size(w, h):
        return None

    score = 0
    if has_positive:
        score += 100
        if stem_lower in ("preview", "cover", "thumbnail", "thumb", "render", "预览", "封面", "渲染"):
            score += 40
    elif in_preview_subdir:
        score += 50
    else:
        # Generic non-POT image in root folder (e.g. 1080x1920 or 1920x1080 render named after model)
        score += 15

    # Slight preference for higher resolution renders (capped)
    if w >= 512 or h >= 512:
        score += 10
    if img_path.suffix.lower() == ".png":
        score += 2
    return score


def find_existing_preview(work_dir: Path) -> Optional[Path]:
    """Locate the best existing preview/render image in `work_dir`, ignoring UV texture sheets."""
    if not work_dir.is_dir():
        return None

    scored: List[Tuple[int, float, Path]] = []

    try:
        entries = list(work_dir.iterdir())
    except OSError:
        return None

    for entry in entries:
        if entry.is_file() and entry.suffix.lower() in IMAGE_EXTENSIONS:
            score = _score_preview_candidate(entry, in_preview_subdir=False)
            if score is not None:
                try:
                    mtime = entry.stat().st_mtime
                except OSError:
                    mtime = 0.0
                scored.append((score, mtime, entry))
        elif entry.is_dir():
            sub_l = entry.name.lower()
            if sub_l in IGNORED_SUBDIRS or sub_l.startswith("."):
                continue
            if sub_l in PREVIEW_SUBDIRS:
                try:
                    sub_entries = list(entry.iterdir())
                except OSError:
                    continue
                for sub_file in sub_entries:
                    if sub_file.is_file() and sub_file.suffix.lower() in IMAGE_EXTENSIONS:
                        score = _score_preview_candidate(sub_file, in_preview_subdir=True)
                        if score is not None:
                            try:
                                mtime = sub_file.stat().st_mtime
                            except OSError:
                                mtime = 0.0
                            scored.append((score, mtime, sub_file))

    if not scored:
        return None

    scored.sort(key=lambda item: (item[0], item[1]), reverse=True)
    return scored[0][2]


def find_best_blend(work_dir: Path, explicit_blend: Optional[str] = None) -> Optional[Path]:
    """Select the primary `.blend` file for a variant folder."""
    if explicit_blend:
        p = Path(explicit_blend)
        return p if p.is_file() else None

    if not work_dir.is_dir():
        return None

    def _collect_blends(folder: Path) -> List[Path]:
        found: List[Path] = []
        try:
            for item in folder.iterdir():
                if item.is_file() and item.suffix.lower() == ".blend":
                    found.append(item)
        except OSError:
            pass
        return found

    candidates = _collect_blends(work_dir)
    if not candidates:
        try:
            for sub in work_dir.iterdir():
                if not sub.is_dir():
                    continue
                sub_l = sub.name.lower()
                if sub_l in IGNORED_SUBDIRS or sub_l.startswith(".") or "savepoints" in sub_l:
                    continue
                candidates.extend(_collect_blends(sub))
        except OSError:
            pass

    if not candidates:
        return None

    def _blend_rank(p: Path) -> Tuple[int, float, int]:
        stem_l = p.stem.lower()
        is_backup = any(tok in stem_l for tok in ("backup", "bak", "autosave", "recover", "temp", "tmp"))
        try:
            st = p.stat()
            mtime = st.st_mtime
            size = st.st_size
        except OSError:
            mtime = 0.0
            size = 0
        return (0 if is_backup else 1, mtime, size)

    candidates.sort(key=_blend_rank, reverse=True)
    return candidates[0]


def _save_existing_preview_as_png(
    src_img: Path,
    out_path: Path,
    width: int,
    height: int,
    fit: str,
) -> Tuple[int, int]:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    if HAS_PILLOW and Image is not None:
        with Image.open(src_img) as im:
            resized = resize_pil_image(im, width=width, height=height, fit=fit)  # type: ignore[arg-type]
            resized.save(out_path, format="PNG", optimize=True)
            return resized.width, resized.height

    # Fallback without Pillow: if already a PNG, copy directly
    if src_img.suffix.lower() == ".png":
        shutil.copy2(src_img, out_path)
        info = get_texture_info(out_path)
        return int(info.get("width", 0)), int(info.get("height", 0))

    raise RuntimeError("Pillow is required to convert non-PNG preview images to PNG")


def run_thumb_pipeline(
    work_dir: Optional[str],
    out_path: str,
    blend_path: Optional[str] = None,
    blender_exe: Optional[str] = None,
    mode: str = "auto",
    width: int = 512,
    height: int = 512,
    fit: str = "contain",
    engine: str = "auto",
    timeout: float = 90.0,
) -> Dict[str, Any]:
    """Execute the smart thumbnail strategy and return structured camelCase JSON payload."""
    out_file = Path(out_path)
    explicit_work_dir: Optional[Path] = Path(work_dir) if work_dir else None
    resolved_work_dir: Optional[Path] = explicit_work_dir or (
        Path(blend_path).parent if blend_path else None
    )

    if resolved_work_dir is None and not blend_path:
        return {
            "ok": False,
            "source": "none",
            "outputPath": None,
            "width": 0,
            "height": 0,
            "error": "Either --work-dir or --blend must be provided",
        }

    # (a) Existing preview image (only when --work-dir is specified, in auto / fast modes)
    if mode in ("auto", "fast") and explicit_work_dir is not None:
        existing = find_existing_preview(explicit_work_dir)
        if existing is not None:
            try:
                final_w, final_h = _save_existing_preview_as_png(
                    existing, out_file, width=width, height=height, fit=fit
                )
                return {
                    "ok": True,
                    "source": "existing_preview",
                    "sourcePath": str(existing.resolve()),
                    "outputPath": str(out_file.resolve()),
                    "width": final_w,
                    "height": final_h,
                }
            except Exception:
                # Fall through to .blend extraction if preview conversion failed
                pass

    selected_blend = (
        find_best_blend(resolved_work_dir, explicit_blend=blend_path)
        if resolved_work_dir is not None
        else (Path(blend_path) if blend_path and Path(blend_path).is_file() else None)
    )

    # (b) Fast embedded `.blend` TEST block thumbnail (in auto / fast modes)
    if mode in ("auto", "fast") and selected_blend is not None:
        ext_res = extract_blend_thumbnail(
            selected_blend,
            out_file,
            width=width,
            height=height,
            fit=fit,  # type: ignore[arg-type]
        )
        if ext_res.ok:
            return {
                "ok": True,
                "source": "blend_embedded",
                "sourcePath": str(selected_blend.resolve()),
                "outputPath": ext_res.output_path,
                "width": ext_res.width,
                "height": ext_res.height,
            }

    # (c) Blender background studio render (in blender mode, or auto fallback)
    if mode in ("auto", "blender"):
        if selected_blend is not None:
            exe = find_blender_executable(blender_exe)
            if exe is not None:
                render_res = render_blend_thumbnail(
                    selected_blend,
                    out_file,
                    width=width,
                    height=height,
                    blender_exe=exe,
                    engine=engine,
                    timeout=timeout,
                )
                if render_res.ok:
                    return {
                        "ok": True,
                        "source": "blender_render",
                        "sourcePath": str(selected_blend.resolve()),
                        "outputPath": render_res.output_path,
                        "width": render_res.width,
                        "height": render_res.height,
                    }
                if mode == "blender":
                    return {
                        "ok": False,
                        "source": "none",
                        "outputPath": None,
                        "width": 0,
                        "height": 0,
                        "error": render_res.error or "Blender render failed",
                        "stderrTail": render_res.stderr_tail,
                    }
            elif mode == "blender":
                return {
                    "ok": False,
                    "source": "none",
                    "outputPath": None,
                    "width": 0,
                    "height": 0,
                    "error": "Blender executable not found",
                }
        elif mode == "blender":
            return {
                "ok": False,
                "source": "none",
                "outputPath": None,
                "width": 0,
                "height": 0,
                "error": "No .blend file found for Blender studio rendering",
            }

    # (d) Graceful `none` result when no preview source is available
    return {
        "ok": True,
        "source": "none",
        "outputPath": None,
        "width": 0,
        "height": 0,
    }


def run_health_check(blender_exe: Optional[str] = None) -> Dict[str, Any]:
    """Report Python runtime, Pillow, Zstandard, MCP SDK, and Blender availability."""
    pillow_ver = None
    if HAS_PILLOW and Image is not None:
        try:
            import PIL  # type: ignore

            pillow_ver = getattr(PIL, "__version__", None)
        except Exception:
            pillow_ver = None

    zstd_ver = None
    if HAS_ZSTANDARD:
        try:
            import zstandard  # type: ignore

            zstd_ver = getattr(zstandard, "__version__", None)
        except Exception:
            zstd_ver = None

    mcp_sdk_available = importlib.util.find_spec("mcp") is not None
    found_blender = find_blender_executable(blender_exe)
    blender_ver = get_blender_version(found_blender) if found_blender else None

    return {
        "ok": True,
        "workerVersion": __version__,
        "pythonVersion": platform.python_version(),
        "pythonExecutable": sys.executable,
        "pillowAvailable": HAS_PILLOW,
        "pillowVersion": pillow_ver,
        "zstandardAvailable": HAS_ZSTANDARD,
        "zstandardVersion": zstd_ver,
        "mcpSdkAvailable": mcp_sdk_available,
        "blenderAvailable": found_blender is not None,
        "blenderPath": found_blender,
        "blenderVersion": blender_ver,
    }


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m model_vault_worker",
        description="Model Vault Python sidecar: thumbnail pipeline, texture inspection, and MCP server",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    # thumb
    p_thumb = sub.add_parser("thumb", help="Extract or render a variant preview thumbnail PNG")
    p_thumb.add_argument("--work-dir", dest="work_dir", default=None, help="Variant directory to inspect")
    p_thumb.add_argument("--out", required=True, help="Output PNG path")
    p_thumb.add_argument("--blend", default=None, help="Explicit .blend file path")
    p_thumb.add_argument("--blender-exe", dest="blender_exe", default=None, help="Explicit Blender executable path")
    p_thumb.add_argument(
        "--mode",
        choices=("auto", "fast", "blender"),
        default="auto",
        help="Thumbnail strategy: auto (preview->embedded->blender), fast (no blender), blender (force studio render)",
    )
    p_thumb.add_argument("--width", type=int, default=512, help="Target thumbnail width")
    p_thumb.add_argument("--height", type=int, default=512, help="Target thumbnail height")
    p_thumb.add_argument(
        "--fit",
        choices=("contain", "cover", "native"),
        default="contain",
        help="Resize fit mode for extracted/existing images",
    )
    p_thumb.add_argument(
        "--engine",
        choices=("auto", "workbench", "eevee"),
        default="auto",
        help="Blender render engine when studio rendering",
    )
    p_thumb.add_argument("--timeout", type=float, default=90.0, help="Blender render timeout in seconds")

    # texture-info
    p_tex = sub.add_parser("texture-info", help="Inspect image dimensions, format, mode, and file size")
    p_tex.add_argument("--path", required=True, help="Path to image/texture file")

    # index-blend (M4)
    p_idx = sub.add_parser(
        "index-blend",
        help="Read-only Blender part & dependency indexer (collections, meshes, shape keys, armature, images)",
    )
    p_idx.add_argument("--blend", required=True, help="Path to source .blend file (read-only)")
    p_idx.add_argument(
        "--slot-rules-json",
        dest="slot_rules_json",
        default=None,
        help="Optional JSON file containing custom/built-in PartSlotDefinition classification rules",
    )
    p_idx.add_argument("--blender-exe", dest="blender_exe", default=None, help="Optional Blender executable path")
    p_idx.add_argument("--timeout", type=float, default=90.0, help="Blender indexing timeout in seconds")

    # export-glb (M6)
    p_glb = sub.add_parser(
        "export-glb",
        help="Read-only Blender display-only GLB preview exporter (hides MMD physics helpers)",
    )
    p_glb.add_argument("--blend", required=True, help="Path to source .blend file (read-only)")
    p_glb.add_argument("--out", required=True, help="Output .glb file path")
    p_glb.add_argument("--objects", default=None, help="Optional comma-separated mesh object names to export")
    p_glb.add_argument("--object", dest="object_list", action="append", default=[], help="Optional repeatable mesh object name")
    p_glb.add_argument("--draco", action="store_true", help="Enable Draco mesh compression if supported")
    p_glb.add_argument("--no-apply-modifiers", action="store_true", help="Do not apply modifiers during export")
    p_glb.add_argument(
        "--max-texture-size",
        dest="max_texture_size",
        type=int,
        default=1024,
        help="Max texture dimension in pixels for in-memory downscaling (0 disables)",
    )
    p_glb.add_argument(
        "--image-format",
        dest="image_format",
        type=lambda s: str(s).strip().upper(),
        choices=("AUTO", "JPEG", "WEBP", "NONE"),
        default="WEBP",
        help="Embedded glTF image format (falls back safely if unsupported by Blender RNA)",
    )
    p_glb.add_argument(
        "--image-quality",
        dest="image_quality",
        type=int,
        default=82,
        help="Embedded WEBP/JPEG compression quality (1-100)",
    )
    p_glb.add_argument(
        "--max-subsurf-level",
        dest="max_subsurf_level",
        type=int,
        default=1,
        help="Cap SUBSURF modifier levels/render_levels in memory (-1 leaves unchanged)",
    )
    p_glb.add_argument("--blender-exe", dest="blender_exe", default=None, help="Optional Blender executable path")
    p_glb.add_argument("--timeout", type=float, default=120.0, help="Blender export timeout in seconds")

    # extract-blend-part (M7)
    p_ext = sub.add_parser(
        "extract-blend-part",
        help="Extract mesh object(s) + armature + deps into a standalone .blend with Pass-2 re-open verification",
    )
    p_ext.add_argument("--blend", required=True, help="Path to source .blend file (read-only)")
    p_ext.add_argument("--out", required=True, help="Output standalone part .blend path")
    p_ext.add_argument("--objects", default=None, help="Comma-separated mesh object names to extract")
    p_ext.add_argument("--object", dest="object_list", action="append", default=[], help="Repeatable mesh object name to extract")
    p_ext.add_argument("--no-armature", action="store_true", help="Exclude parent/modifier armature from extracted part")
    p_ext.add_argument("--no-pack-images", action="store_true", help="Absolutize instead of packing external image textures")
    p_ext.add_argument(
        "--no-physics-helpers",
        dest="no_physics_helpers",
        action="store_true",
        help="Exclude associated MMD/Blender physics helpers (rigidbodies/joints) from extracted part",
    )
    p_ext.add_argument("--no-verify", action="store_true", help="Skip Pass-2 re-open verification")
    p_ext.add_argument("--blender-exe", dest="blender_exe", default=None, help="Optional Blender executable path")
    p_ext.add_argument("--timeout", type=float, default=120.0, help="Per-pass Blender timeout in seconds")

    # assemble-blend (M8)
    p_asm = sub.add_parser(
        "assemble-blend",
        help="Assemble base body .blend + selected part .blend files into a new .blend with Pass-2 verification",
    )
    p_asm.add_argument("--base", required=True, help="Path to base body .blend file (read-only)")
    p_asm.add_argument("--part", dest="parts", action="append", default=[], help="Part .blend file path (repeatable)")
    p_asm.add_argument("--parts", dest="parts_csv", default=None, help="Optional comma-separated part .blend paths")
    p_asm.add_argument("--out", required=True, help="Output assembled .blend file path")
    p_asm.add_argument("--hide-base-objects", default=None, help="Optional comma-separated base object names to hide")
    p_asm.add_argument("--recipe-json", dest="recipe_json", default=None, help="Optional AssemblyRecipeV1 JSON path")
    p_asm.add_argument("--hooks-dir", dest="hooks_dir", default=None, help="Explicit allow-listed hooks directory")
    p_asm.add_argument(
        "--armature-merge-policy",
        dest="armature_merge_policy",
        choices=("merge_incremental_bones", "rebind_only", "keep_separate"),
        default=None,
        help="Armature merge strategy (overrides recipe default)",
    )
    p_asm.add_argument(
        "--preserve-physics-helpers",
        dest="preserve_physics_helpers",
        action="store_true",
        help="Preserve part MMD/Blender rigidbody and joint helper objects in MV_AssembledPhysics",
    )
    p_asm.add_argument(
        "--prune-unused-bones",
        dest="prune_unused_bones",
        action="store_true",
        help="Prune non-core bones not weighted by active kept meshes (and matching armature drivers)",
    )
    p_asm_orphan = p_asm.add_mutually_exclusive_group()
    p_asm_orphan.add_argument(
        "--prune-orphan-physics",
        dest="prune_orphan_physics_helpers",
        action="store_true",
        default=None,
        help="Prune orphan rigidbodies/joints whose bound bones or partner rigidbodies were removed",
    )
    p_asm_orphan.add_argument(
        "--no-prune-orphan-physics",
        dest="prune_orphan_physics_helpers",
        action="store_false",
        help="Disable orphan physics helper pruning even when hiding base objects or pruning bones",
    )
    p_asm.add_argument("--no-pack-images", action="store_true", help="Absolutize instead of packing external image textures")
    p_asm.add_argument("--no-verify", action="store_true", help="Skip Pass-2 re-open verification")
    p_asm.add_argument("--blender-exe", dest="blender_exe", default=None, help="Optional Blender executable path")
    p_asm.add_argument("--timeout", type=float, default=180.0, help="Per-pass Blender timeout in seconds")

    # verify-assembly (standalone Pass-2 consistency verification)
    p_ver = sub.add_parser(
        "verify-assembly",
        help="Run standalone read-only Pass-2 consistency verification on a .blend file",
    )
    p_ver.add_argument("--blend", required=True, help="Path to .blend file to verify (read-only)")
    p_ver.add_argument("--expect-objects", dest="expect_objects", default=None, help="Optional comma-separated expected object names")
    p_ver.add_argument("--object", dest="object_list", action="append", default=[], help="Optional repeatable expected object name")
    p_ver.add_argument("--pose-bones", dest="pose_bones", default=None, help="Optional comma-separated bones to pose-test")
    p_ver.add_argument("--pose-bone", dest="pose_bone_list", action="append", default=[], help="Optional repeatable bone name to pose-test")
    p_ver.add_argument("--no-pose-check", dest="no_pose_check", action="store_true", help="Disable pose deformation check")
    p_ver.add_argument("--recipe-json", dest="recipe_json", default=None, help="Optional AssemblyRecipeV1 JSON path")
    p_ver.add_argument("--hooks-dir", dest="hooks_dir", default=None, help="Explicit allow-listed hooks directory")
    p_ver.add_argument("--reference-blend", dest="reference_blend", default=None, help="Optional reference .blend for parity check")
    p_ver.add_argument("--max-vertex-delta", dest="max_vertex_delta", type=float, default=None, help="Vertex/UV/weight/shape-key tolerance")
    p_ver.add_argument("--no-check-drivers", dest="no_check_drivers", action="store_true", help="Skip driver integrity audit")
    p_ver.add_argument("--no-check-shape-keys", dest="no_check_shape_keys", action="store_true", help="Skip shape key evaluation audit")
    p_ver.add_argument("--strict-images", dest="strict_images", action="store_true", help="Fail if external images are missing")
    p_ver.add_argument("--blender-exe", dest="blender_exe", default=None, help="Optional Blender executable path")
    p_ver.add_argument("--timeout", type=float, default=90.0, help="Blender verification timeout in seconds")

    # health
    p_health = sub.add_parser("health", help="Check Python, Pillow, Zstandard, and Blender availability")
    p_health.add_argument("--blender-exe", dest="blender_exe", default=None, help="Optional Blender executable path")

    # mcp
    p_mcp = sub.add_parser("mcp", help="Run the stdio MCP server targeting Model Manager HTTP API")
    p_mcp.add_argument(
        "--api-url",
        dest="api_url",
        default=None,
        help="Model Manager HTTP API base URL (default: env MODEL_VAULT_API_URL or http://127.0.0.1:17420)",
    )
    p_mcp.add_argument(
        "--api-token",
        dest="api_token",
        default=None,
        help="Optional API token for NAS Docker auth (default: env MODEL_VAULT_API_TOKEN)",
    )
    return parser


def _collect_csv_and_list(csv_val: Optional[str], list_val: Sequence[str]) -> List[str]:
    out: List[str] = []
    if csv_val:
        out.extend(s.strip() for s in csv_val.split(",") if s.strip())
    for item in list_val:
        if item and str(item).strip():
            out.append(str(item).strip())
    # Deduplicate preserving order
    deduped: List[str] = []
    seen = set()
    for s in out:
        if s not in seen:
            seen.add(s)
            deduped.append(s)
    return deduped


def main(argv: Optional[Sequence[str]] = None) -> int:
    _configure_utf8_stdio()
    parser = build_parser()
    args = parser.parse_args(argv)

    if args.command == "thumb":
        result = run_thumb_pipeline(
            work_dir=args.work_dir,
            out_path=args.out,
            blend_path=args.blend,
            blender_exe=args.blender_exe,
            mode=args.mode,
            width=args.width,
            height=args.height,
            fit=args.fit,
            engine=args.engine,
            timeout=args.timeout,
        )
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("ok") else 1

    if args.command == "texture-info":
        result = get_texture_info(args.path)
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("ok") else 1

    if args.command == "index-blend":
        from .blend_parts import index_blend_parts

        result = index_blend_parts(
            blend_path=args.blend,
            blender_exe=args.blender_exe,
            slot_rules_json=args.slot_rules_json,
            timeout=args.timeout,
        )
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("ok") else 1

    if args.command == "export-glb":
        from .glb_preview import export_blend_to_glb

        objs = _collect_csv_and_list(args.objects, args.object_list)
        result = export_blend_to_glb(
            blend_path=args.blend,
            out_path=args.out,
            blender_exe=args.blender_exe,
            objects=objs or None,
            draco=bool(args.draco),
            apply_modifiers=not bool(args.no_apply_modifiers),
            max_texture_size=args.max_texture_size,
            image_format=args.image_format,
            image_quality=args.image_quality,
            max_subsurf_level=args.max_subsurf_level,
            timeout=args.timeout,
        )
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("ok") else 1

    if args.command == "extract-blend-part":
        from .blend_assembly import extract_blend_part

        objs = _collect_csv_and_list(args.objects, args.object_list)
        result = extract_blend_part(
            blend_path=args.blend,
            out_path=args.out,
            objects=objs,
            include_armature=not bool(args.no_armature),
            pack_images=not bool(args.no_pack_images),
            include_physics_helpers=not bool(args.no_physics_helpers),
            verify=not bool(args.no_verify),
            blender_exe=args.blender_exe,
            timeout=args.timeout,
        )
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("ok") else 1

    if args.command == "assemble-blend":
        from .blend_assembly import assemble_blend

        parts = _collect_csv_and_list(args.parts_csv, args.parts)
        hide_base = _collect_csv_and_list(args.hide_base_objects, [])
        result = assemble_blend(
            base_blend=args.base,
            part_blends=parts,
            out_path=args.out,
            hide_base_objects=hide_base or None,
            pack_images=not bool(args.no_pack_images),
            verify=not bool(args.no_verify),
            recipe_json=args.recipe_json,
            hooks_dir=args.hooks_dir,
            armature_merge_policy=args.armature_merge_policy,
            preserve_physics_helpers=bool(args.preserve_physics_helpers),
            prune_unused_bones=bool(args.prune_unused_bones),
            prune_orphan_physics_helpers=args.prune_orphan_physics_helpers,
            blender_exe=args.blender_exe,
            timeout=args.timeout,
        )
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("ok") else 1

    if args.command == "verify-assembly":
        from .blend_assembly import verify_blend_reopen

        expect_objs = _collect_csv_and_list(args.expect_objects, args.object_list)
        pose_bones = _collect_csv_and_list(args.pose_bones, args.pose_bone_list)
        result = verify_blend_reopen(
            blend_path=args.blend,
            expect_objects=expect_objs or None,
            pose_check=not bool(args.no_pose_check),
            pose_bones=pose_bones or None,
            strict_images=bool(args.strict_images),
            recipe_json=args.recipe_json,
            hooks_dir=args.hooks_dir,
            reference_blend=args.reference_blend,
            max_vertex_delta=args.max_vertex_delta,
            check_drivers=not bool(args.no_check_drivers),
            check_shape_keys=not bool(args.no_check_shape_keys),
            blender_exe=args.blender_exe,
            timeout=args.timeout,
        )
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result.get("passed") else 1

    if args.command == "health":
        result = run_health_check(blender_exe=args.blender_exe)
        print(json.dumps(result, ensure_ascii=False))
        return 0

    if args.command == "mcp":
        from .mcp_server import run_stdio_server

        run_stdio_server(api_url=args.api_url, api_token=args.api_token)
        return 0

    parser.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
