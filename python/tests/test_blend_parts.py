"""Tests for M4 read-only `.blend` part & dependency indexer (`blend_parts.py`)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

from model_vault_worker.blend_parts import build_index_blend_command, index_blend_parts
from model_vault_worker.blender_render import build_blender_command, find_blender_executable

PYTHON_ROOT = Path(__file__).resolve().parent.parent
ANCHORAGE_BL_DIR = Path(r"F:\blender\安克雷奇_正式版1\02_Blender")
SHIRT_BLEND = ANCHORAGE_BL_DIR / "安克雷奇_偏肩长上衣_正式版1.blend"
MOON_BLEND = ANCHORAGE_BL_DIR / "安克雷奇_舟畔共明月_正式版1.blend"
FULL_BLEND = ANCHORAGE_BL_DIR / "安克雷奇_原服装完整版_正式版1.blend"


def test_blender_commands_always_enforce_factory_startup_and_disable_autoexec(tmp_path: Path):
    dummy_blend = tmp_path / "model.blend"
    dummy_out = tmp_path / "thumb.png"

    idx_cmd = build_index_blend_command("blender", dummy_blend)
    assert "-b" in idx_cmd
    assert "--factory-startup" in idx_cmd
    assert "--disable-autoexec" in idx_cmd

    render_cmd = build_blender_command("blender", dummy_blend, dummy_out)
    assert "-b" in render_cmd
    assert "--factory-startup" in render_cmd
    assert "--disable-autoexec" in render_cmd


def test_index_blend_parts_missing_file(tmp_path: Path):
    res = index_blend_parts(tmp_path / "does_not_exist.blend")
    assert res["ok"] is False
    assert res["errorCode"] == "FILE_NOT_FOUND"


@pytest.mark.skipif(
    find_blender_executable() is None or not SHIRT_BLEND.is_file(),
    reason="Blender executable or real Anchorage shirt .blend fixture not available",
)
def test_real_blend_part_index_shirt_excludes_rigidbodies_and_read_only():
    before = (SHIRT_BLEND.stat().st_mtime_ns, SHIRT_BLEND.stat().st_size)

    res = index_blend_parts(SHIRT_BLEND)
    assert res["ok"] is True
    assert res["partCount"] >= 20
    assert res["physicsObjectCount"] > 100

    by_name = {p["objectName"]: p for p in res["parts"]}
    assert "AC_T_01_偏肩长上衣" in by_name
    shirt = by_name["AC_T_01_偏肩长上衣"]
    assert shirt["vertexCount"] == 41052
    assert shirt["shapeKeyCount"] == 25
    assert shirt["armatureName"] == "AC_Body_Rig"
    assert shirt["slotGuess"] == "top"
    assert shirt["needsReview"] is False

    # Verify zero MMD rigidbody proxy meshes leaked into wardrobe parts
    for name in by_name:
        assert not name.startswith("000_"), f"Rigidbody proxy leaked into parts: {name}"
        assert "rigidbody" not in name.lower()

    assert (SHIRT_BLEND.stat().st_mtime_ns, SHIRT_BLEND.stat().st_size) == before


@pytest.mark.skipif(
    find_blender_executable() is None or not MOON_BLEND.is_file(),
    reason="Blender executable or real Anchorage Moon .blend fixture not available",
)
def test_real_blend_part_index_moon_modular_parts():
    before = (MOON_BLEND.stat().st_mtime_ns, MOON_BLEND.stat().st_size)

    res = index_blend_parts(MOON_BLEND)
    assert res["ok"] is True
    assert res["partCount"] >= 50
    assert res["physicsObjectCount"] > 100

    names = [p["objectName"] for p in res["parts"]]
    assert any("旗袍" in n for n in names)
    assert any("三股辫" in n for n in names)
    assert any("鞋" in n for n in names)
    assert all(not n.startswith("000_") for n in names)

    assert (MOON_BLEND.stat().st_mtime_ns, MOON_BLEND.stat().st_size) == before


@pytest.mark.skipif(
    find_blender_executable() is None or not FULL_BLEND.is_file(),
    reason="Blender executable or real Anchorage Full .blend fixture not available",
)
def test_real_blend_part_index_full_flags_merged_mesh_needs_review_and_cli_json():
    before = (FULL_BLEND.stat().st_mtime_ns, FULL_BLEND.stat().st_size)

    env = dict(os.environ)
    env["PYTHONPATH"] = str(PYTHON_ROOT)
    proc = subprocess.run(
        [sys.executable, "-m", "model_vault_worker", "index-blend", "--blend", str(FULL_BLEND)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        timeout=90,
        check=True,
    )
    data = json.loads(proc.stdout)
    assert data["ok"] is True
    by_name = {p["objectName"]: p for p in data["parts"]}
    assert "AC_Full" in by_name
    ac_full = by_name["AC_Full"]
    assert ac_full["materialCount"] == 25
    assert ac_full["needsReview"] is True
    assert ac_full["armatureName"] == "AC_Full_Rig"
    assert all(not n.startswith("000_") for n in by_name)

    assert (FULL_BLEND.stat().st_mtime_ns, FULL_BLEND.stat().st_size) == before
