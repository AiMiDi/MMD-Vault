"""Tests for M6 display-only GLB export (`glb_preview.py`) and M7/M8 BL extract & assemble (`blend_assembly.py`)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

from model_vault_worker.blend_assembly import (
    assemble_blend,
    build_assemble_blend_command,
    build_extract_part_command,
    build_verify_blend_command,
    extract_blend_part,
)
from model_vault_worker.blender_render import find_blender_executable
from model_vault_worker.glb_preview import build_export_glb_command, export_blend_to_glb

PYTHON_ROOT = Path(__file__).resolve().parent.parent
ANCHORAGE_BL_DIR = Path(r"F:\blender\安克雷奇_正式版1\02_Blender")
SHIRT_BLEND = ANCHORAGE_BL_DIR / "安克雷奇_偏肩长上衣_正式版1.blend"
BODY_BLEND = ANCHORAGE_BL_DIR / "安克雷奇_原头素体_正式版1.blend"


def test_rebind_mesh_driver_dependency_without_appending_duplicate_body(tmp_path: Path):
    exe = find_blender_executable()
    if not exe:
        pytest.skip("Blender required")

    def run(code, *files):
        subprocess.run(
            [exe, "-b", "--factory-startup", "--disable-autoexec", *map(str, files),
             "--python-exit-code", "1", "--python-expr", code],
            cwd=tmp_path, check=True, capture_output=True, timeout=90,
        )

    run("""
import bpy, os
body = bpy.data.objects['Cube']
body.name = 'Body.001'
def save(name):
    bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(name), copy=True)
save('missing.blend')
body['enabled'] = 1
save('base.blend')
bpy.ops.mesh.primitive_plane_add()
part = bpy.context.object
part.name = 'Ribbon'
driver = part.driver_add('hide_render').driver
var = driver.variables.new()
var.name = 'flag'
var.targets[0].id = body
var.targets[0].data_path = '["enabled"]'
driver.expression = '1-flag'
save('source.blend')
""")
    part = tmp_path / "part.blend"
    dst = tmp_path / "assembled.blend"
    result = extract_blend_part(tmp_path / "source.blend", part, ["Ribbon"], blender_exe=exe)
    assert result["ok"], result
    failed = assemble_blend(tmp_path / "missing.blend", [part], dst, blender_exe=exe)
    assert failed["errorCode"] == "DRIVER_SOURCE_MISMATCH", failed
    assert not dst.exists()
    result = assemble_blend(tmp_path / "base.blend", [part], dst, blender_exe=exe)
    assert result["ok"] and result["verified"], result
    run("""
import bpy
meshes = {o.name for o in bpy.context.scene.objects if o.type == 'MESH'}
assert meshes == {'Body.001', 'Ribbon'}, meshes
base = bpy.data.objects['Body.001']
part = bpy.data.objects['Ribbon']
for state in (0, 1):
    base['enabled'] = state
    base.update_tag()
    bpy.context.view_layer.update()
    assert part.hide_render == (not state)
""", dst)


def test_glb_and_assembly_commands_always_pass_safety_flags(tmp_path: Path):
    src = tmp_path / "base.blend"
    part = tmp_path / "part.blend"
    out_glb = tmp_path / "out.glb"
    out_blend = tmp_path / "out.blend"

    for cmd in (
        build_export_glb_command("blender", src, out_glb),
        build_extract_part_command("blender", src, out_blend, objects=["Shirt"]),
        build_assemble_blend_command("blender", src, [part], out_blend),
        build_verify_blend_command("blender", out_blend, expect_objects=["Shirt"], pose_check=True),
    ):
        assert "-b" in cmd
        assert "--factory-startup" in cmd
        assert "--disable-autoexec" in cmd


def test_overwrite_guards_and_validation_errors(tmp_path: Path):
    src = tmp_path / "source.blend"
    src.write_bytes(b"BLENDER-dummy")
    part = tmp_path / "part.blend"
    part.write_bytes(b"BLENDER-dummy")

    r_glb = export_blend_to_glb(src, src)
    assert r_glb["ok"] is False
    assert r_glb["errorCode"] == "OVERWRITE_FORBIDDEN"

    r_ext_ow = extract_blend_part(src, src, objects=["MeshA"])
    assert r_ext_ow["ok"] is False
    assert r_ext_ow["errorCode"] == "OVERWRITE_FORBIDDEN"

    r_ext_empty = extract_blend_part(src, tmp_path / "out.blend", objects=[])
    assert r_ext_empty["ok"] is False
    assert r_ext_empty["errorCode"] == "NO_OBJECTS_SPECIFIED"

    r_asm_ow_base = assemble_blend(src, [part], src)
    assert r_asm_ow_base["ok"] is False
    assert r_asm_ow_base["errorCode"] == "OVERWRITE_FORBIDDEN"

    r_asm_ow_part = assemble_blend(src, [part], part)
    assert r_asm_ow_part["ok"] is False
    assert r_asm_ow_part["errorCode"] == "OVERWRITE_FORBIDDEN"

    r_asm_empty = assemble_blend(src, [], tmp_path / "assembled.blend")
    assert r_asm_empty["ok"] is False
    assert r_asm_empty["errorCode"] == "NO_PARTS_SPECIFIED"


@pytest.mark.skipif(
    find_blender_executable() is None or not BODY_BLEND.is_file(),
    reason="Blender executable or real Anchorage body .blend fixture not available",
)
def test_real_cli_export_glb_preview_read_only(tmp_path: Path):
    before = (BODY_BLEND.stat().st_mtime_ns, BODY_BLEND.stat().st_size)
    out_glb = tmp_path / "anchorage_body.glb"

    env = dict(os.environ)
    env["PYTHONPATH"] = str(PYTHON_ROOT)
    proc = subprocess.run(
        [
            sys.executable,
            "-m",
            "model_vault_worker",
            "export-glb",
            "--blend",
            str(BODY_BLEND),
            "--out",
            str(out_glb),
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        timeout=120,
        check=True,
    )
    data = json.loads(proc.stdout)
    assert data["ok"] is True
    assert data["displayOnly"] is True
    assert data["meshCount"] >= 1
    assert data["hiddenHelperCount"] > 50
    assert out_glb.is_file()
    assert out_glb.read_bytes()[:4] == b"glTF"
    assert out_glb.stat().st_size > 10_000
    assert (BODY_BLEND.stat().st_mtime_ns, BODY_BLEND.stat().st_size) == before


@pytest.mark.skipif(
    find_blender_executable() is None or not SHIRT_BLEND.is_file() or not BODY_BLEND.is_file(),
    reason="Blender executable or real Anchorage .blend fixtures not available",
)
def test_real_cli_l2_extract_and_l3_assemble_with_pass2_verification(tmp_path: Path):
    before_shirt = (SHIRT_BLEND.stat().st_mtime_ns, SHIRT_BLEND.stat().st_size)
    before_body = (BODY_BLEND.stat().st_mtime_ns, BODY_BLEND.stat().st_size)

    part_out = tmp_path / "AC_T_01_part.blend"
    asm_out = tmp_path / "AC_assembled.blend"

    env = dict(os.environ)
    env["PYTHONPATH"] = str(PYTHON_ROOT)

    # M7: L2 extract + Pass-2 independent Blender re-open verification
    p_ext = subprocess.run(
        [
            sys.executable,
            "-m",
            "model_vault_worker",
            "extract-blend-part",
            "--blend",
            str(SHIRT_BLEND),
            "--objects",
            "AC_T_01_偏肩长上衣",
            "--out",
            str(part_out),
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        timeout=180,
        check=True,
    )
    ext = json.loads(p_ext.stdout)
    assert ext["ok"] is True
    assert ext["verified"] is True
    assert ext["extractedMeshes"] == ["AC_T_01_偏肩长上衣"]
    assert ext["extractedArmatures"] == ["AC_Body_Rig"]
    assert ext["vertexCount"] == 41052
    assert ext["shapeKeyCounts"]["AC_T_01_偏肩长上衣"] == 25
    assert ext["verification"]["passed"] is True
    assert ext["verification"]["missingObjects"] == []
    assert ext["verification"]["missingImages"] == []
    assert ext["verification"]["missingLibraries"] == []
    assert ext["verification"]["nanVertexCount"] == 0
    assert ext["verification"]["poseSanityPassed"] is True
    assert part_out.is_file()

    # M8: L3 assemble + Pass-2 independent Blender re-open & pose sanity verification
    p_asm = subprocess.run(
        [
            sys.executable,
            "-m",
            "model_vault_worker",
            "assemble-blend",
            "--base",
            str(BODY_BLEND),
            "--part",
            str(part_out),
            "--out",
            str(asm_out),
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        timeout=240,
        check=True,
    )
    asm = json.loads(p_asm.stdout)
    assert asm["ok"] is True
    assert asm["verified"] is True
    assert asm["baseArmature"] == "AC_Body_Rig"
    assert "AC_T_01_偏肩长上衣" in asm["assembledMeshes"]
    ver = asm["verification"]
    assert ver["passed"] is True
    assert ver["armatureCount"] == 1
    assert ver["verifiedMeshCount"] == 6
    assert ver["missingObjects"] == []
    assert ver["missingImages"] == []
    assert ver["missingLibraries"] == []
    assert ver["nanVertexCount"] == 0
    assert ver["poseSanityPassed"] is True
    assert ver["shapeKeyCounts"]["AC_Body"] == 116
    assert ver["shapeKeyCounts"]["AC_T_01_偏肩长上衣"] == 25
    assert ver["armatureBindings"]["AC_T_01_偏肩长上衣"] == "AC_Body_Rig"
    assert asm_out.is_file()

    # Strict read-only invariant on all source .blend files
    assert (SHIRT_BLEND.stat().st_mtime_ns, SHIRT_BLEND.stat().st_size) == before_shirt
    assert (BODY_BLEND.stat().st_mtime_ns, BODY_BLEND.stat().st_size) == before_body
