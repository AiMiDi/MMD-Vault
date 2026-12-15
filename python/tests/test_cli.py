"""CLI contract, preview heuristic, and texture-info tests."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

from model_vault_worker.blend_thumb import encode_rgba_to_png_pure_python
from model_vault_worker.cli import (
    _probe_image_pure_python,
    find_existing_preview,
    get_texture_info,
    run_health_check,
    run_thumb_pipeline,
)
from tests.test_blend_thumb import _build_synthetic_blend

PYTHON_ROOT = Path(__file__).resolve().parent.parent


def _write_solid_png(path: Path, width: int, height: int, rgba=(40, 120, 220, 255)) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = bytes(rgba) * (width * height)
    path.write_bytes(encode_rgba_to_png_pure_python(width, height, raw))


def test_health_json_contract():
    res = run_health_check()
    assert res["ok"] is True
    assert isinstance(res["pythonVersion"], str) and res["pythonVersion"]
    assert isinstance(res["pillowAvailable"], bool)
    assert isinstance(res["zstandardAvailable"], bool)
    assert isinstance(res["blenderAvailable"], bool)


def test_texture_info_and_pure_python_probe(tmp_path: Path):
    img_path = tmp_path / "安克雷奇_贴图.png"
    _write_solid_png(img_path, 320, 180)

    info = get_texture_info(img_path)
    assert info["ok"] is True
    assert info["width"] == 320
    assert info["height"] == 180
    assert info["format"] == "PNG"
    assert info["mode"] == "RGBA"
    assert info["fileSize"] == img_path.stat().st_size

    # Also verify zero-dependency pure-Python probe directly
    w, h, fmt, mode = _probe_image_pure_python(img_path)
    assert (w, h, fmt, mode) == (320, 180, "PNG", "RGBA")


def test_preview_heuristic_ignores_uv_textures_and_picks_real_preview(tmp_path: Path):
    variant_dir = tmp_path / "安克雷奇_睡衣"
    # Texture sheets that MUST be ignored
    _write_solid_png(variant_dir / "tex" / "body_albedo.png", 1024, 1024)
    _write_solid_png(variant_dir / "face_normal.png", 512, 512)
    _write_solid_png(variant_dir / "dress_nm.png", 512, 512)
    _write_solid_png(variant_dir / "random_sheet.png", 1024, 1024)  # POT square without preview keyword

    assert find_existing_preview(variant_dir) is None

    # Now add a real preview inside 预览/ or root
    preview_file = variant_dir / "preview.png"
    _write_solid_png(preview_file, 600, 800)
    picked = find_existing_preview(variant_dir)
    assert picked == preview_file


def test_thumb_pipeline_auto_prefers_preview_then_blend_embedded_then_none(tmp_path: Path):
    # Case 1: Only UV textures + synthetic .blend -> must skip UV texture and pick blend_embedded
    v1 = tmp_path / "variant_blend_only"
    _write_solid_png(v1 / "body_albedo.png", 512, 512)
    (v1 / "character.blend").write_bytes(_build_synthetic_blend(width=32, height=32, format_v1=True))

    out1 = tmp_path / "cache" / "v1.png"
    res1 = run_thumb_pipeline(str(v1), str(out1), mode="auto", width=256, height=256)
    assert res1["ok"] is True
    assert res1["source"] == "blend_embedded"
    assert res1["width"] == 256
    assert res1["height"] == 256
    assert Path(res1["outputPath"]).is_file()

    # Case 2: Add render_final.png -> auto picks existing_preview
    _write_solid_png(v1 / "render_final.png", 400, 600)
    out2 = tmp_path / "cache" / "v2.png"
    res2 = run_thumb_pipeline(str(v1), str(out2), mode="auto", width=256, height=256)
    assert res2["ok"] is True
    assert res2["source"] == "existing_preview"
    assert Path(res2["outputPath"]).is_file()

    # Case 3: Empty folder -> ok=true, source="none"
    v_empty = tmp_path / "variant_empty"
    v_empty.mkdir()
    out3 = tmp_path / "cache" / "v3.png"
    res3 = run_thumb_pipeline(str(v_empty), str(out3), mode="fast")
    assert res3["ok"] is True
    assert res3["source"] == "none"
    assert res3["outputPath"] is None


def test_cli_subprocess_utf8_cjk_paths(tmp_path: Path):
    cjk_dir = tmp_path / "纳西莫夫_测试变体"
    cjk_dir.mkdir()
    (cjk_dir / "模型_v1.blend").write_bytes(_build_synthetic_blend(width=16, height=16, format_v1=True))
    out_png = tmp_path / "缩略图输出.png"

    env = dict(os.environ)
    env["PYTHONPATH"] = str(PYTHON_ROOT)

    proc = subprocess.run(
        [
            sys.executable,
            "-m",
            "model_vault_worker",
            "thumb",
            "--work-dir",
            str(cjk_dir),
            "--out",
            str(out_png),
            "--mode",
            "fast",
            "--width",
            "128",
            "--height",
            "128",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        check=True,
    )
    payload = json.loads(proc.stdout.strip())
    assert payload["ok"] is True
    assert payload["source"] == "blend_embedded"
    assert payload["width"] == 128
    assert payload["height"] == 128
    assert out_png.is_file()

    # Also test texture-info CLI subprocess
    proc_tex = subprocess.run(
        [sys.executable, "-m", "model_vault_worker", "texture-info", "--path", str(out_png)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        check=True,
    )
    tex_payload = json.loads(proc_tex.stdout.strip())
    assert tex_payload["ok"] is True
    assert tex_payload["width"] == 128
    assert tex_payload["height"] == 128
    assert tex_payload["format"] == "PNG"
