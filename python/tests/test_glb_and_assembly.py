"""Tests for M6 display-only GLB export (`glb_preview.py`) and M7/M8 BL extract & assemble (`blend_assembly.py`)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from types import SimpleNamespace
from typing import Any, List, Optional
from unittest.mock import patch

import pytest

from model_vault_worker import blender_glb_script, cli
from model_vault_worker.blend_assembly import (
    assemble_blend,
    build_assemble_blend_command,
    build_extract_part_command,
    build_verify_blend_command,
    extract_blend_part,
)
from model_vault_worker.blender_render import find_blender_executable
from model_vault_worker.glb_preview import (
    build_export_glb_command,
    export_blend_to_glb,
    parse_glb_result,
)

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
    assert data["draco"] is False
    assert str(data["generator"]).endswith("-preview-v2")
    assert data["maxTextureSize"] == 1024
    assert data["imageFormat"] in ("WEBP", "JPEG", "AUTO")
    assert isinstance(data["downscaledImageCount"], int)
    assert data["meshCount"] >= 1
    assert data["hiddenHelperCount"] > 50
    assert out_glb.is_file()
    assert out_glb.read_bytes()[:4] == b"glTF"
    assert out_glb.stat().st_size > 10_000
    assert (BODY_BLEND.stat().st_mtime_ns, BODY_BLEND.stat().st_size) == before


def test_glb_command_defaults_and_cli_arg_forwarding(tmp_path: Path):
    src = tmp_path / "model.blend"
    out = tmp_path / "preview.glb"

    cmd = build_export_glb_command("blender", src, out)
    assert "-b" in cmd
    assert "--factory-startup" in cmd
    assert "--disable-autoexec" in cmd
    assert "--draco" not in cmd
    assert cmd[cmd.index("--max-texture-size") + 1] == "1024"
    assert cmd[cmd.index("--image-format") + 1] == "WEBP"
    assert cmd[cmd.index("--image-quality") + 1] == "82"
    assert cmd[cmd.index("--max-subsurf-level") + 1] == "1"

    cmd_custom = build_export_glb_command(
        "blender",
        src,
        out,
        objects=["Head", "Body"],
        draco=False,
        apply_modifiers=False,
        max_texture_size=512,
        image_format="jpeg",
        image_quality=150,
        max_subsurf_level=-1,
    )
    assert "--draco" not in cmd_custom
    assert "--no-apply-modifiers" in cmd_custom
    assert cmd_custom[cmd_custom.index("--objects") + 1] == "Head,Body"
    assert cmd_custom[cmd_custom.index("--max-texture-size") + 1] == "512"
    assert cmd_custom[cmd_custom.index("--image-format") + 1] == "JPEG"
    assert cmd_custom[cmd_custom.index("--image-quality") + 1] == "100"
    assert cmd_custom[cmd_custom.index("--max-subsurf-level") + 1] == "-1"

    with patch("model_vault_worker.glb_preview.export_blend_to_glb") as mock_export:
        mock_export.return_value = {"ok": True, "generator": "blender-5.3.1-preview-v2"}
        rc = cli.main(
            [
                "export-glb",
                "--blend",
                str(src),
                "--out",
                str(out),
                "--max-texture-size",
                "2048",
                "--image-format",
                "webp",
                "--image-quality",
                "75",
                "--max-subsurf-level",
                "2",
            ]
        )
        assert rc == 0
        mock_export.assert_called_once()
        kw = mock_export.call_args.kwargs
        assert kw["draco"] is False
        assert kw["max_texture_size"] == 2048
        assert kw["image_format"] == "WEBP"
        assert kw["image_quality"] == 75
        assert kw["max_subsurf_level"] == 2


def test_parse_glb_result_and_export_normalization(tmp_path: Path):
    stdout = "\n".join(
        [
            "Blender info line",
            "MV_GLB_RESULT:{not-valid-json",
            "MV_GLB_RESULT:"
            + json.dumps(
                {
                    "ok": True,
                    "generator": "blender-5.3.1-preview-v2",
                    "vertexCount": 1234,
                    "faceCount": 567,
                    "maxTextureSize": 1024,
                    "imageFormat": "WEBP",
                    "downscaledImageCount": 3,
                }
            ),
        ]
    )
    parsed = parse_glb_result(stdout)
    assert parsed is not None
    assert parsed["generator"] == "blender-5.3.1-preview-v2"
    assert parsed["downscaledImageCount"] == 3
    assert parsed["vertexCount"] == 1234

    src = tmp_path / "a.blend"
    src.write_bytes(b"BLENDER-dummy")
    dst = tmp_path / "a.glb"

    def fake_run(cmd, **_kwargs):
        assert "--draco" not in cmd
        dst.write_bytes(b"glTF\x02\x00\x00\x00" + b"\x00" * 16)
        return SimpleNamespace(returncode=0, stdout=stdout, stderr="")

    with (
        patch("model_vault_worker.glb_preview.find_blender_executable", return_value="blender"),
        patch("model_vault_worker.glb_preview.subprocess.run", side_effect=fake_run),
    ):
        res = export_blend_to_glb(src, dst)

    assert res["ok"] is True
    assert res["generator"] == "blender-5.3.1-preview-v2"
    assert res["vertexCount"] == 1234
    assert res["faceCount"] == 567
    assert res["fileSize"] == dst.stat().st_size
    assert res["maxTextureSize"] == 1024
    assert res["imageFormat"] == "WEBP"
    assert res["downscaledImageCount"] == 3


def test_rna_enum_fallback_and_quality_prop_selection():
    assert blender_glb_script.resolve_image_format("WEBP", ("AUTO", "JPEG", "WEBP", "NONE")) == "WEBP"
    assert blender_glb_script.resolve_image_format("WEBP", ("AUTO", "JPEG", "NONE")) == "JPEG"
    assert blender_glb_script.resolve_image_format("WEBP", ("AUTO", "NONE")) == "AUTO"
    assert blender_glb_script.resolve_image_format("JPEG", ("AUTO",)) == "AUTO"
    assert blender_glb_script.resolve_image_format("NONE", ("AUTO", "JPEG", "NONE")) == "NONE"

    base_props = {
        "filepath",
        "export_format",
        "use_selection",
        "export_image_format",
        "export_draco_mesh_compression_enable",
    }
    kw_webp, fmt_webp = blender_glb_script.resolve_gltf_export_kwargs(
        valid_props=base_props | {"export_image_quality", "export_jpeg_quality"},
        enum_items_by_prop={"export_image_format": ("AUTO", "JPEG", "WEBP", "NONE")},
        out_path="out.glb",
        apply_modifiers=True,
        draco=False,
        image_format="WEBP",
        image_quality=82,
    )
    assert fmt_webp == "WEBP"
    assert kw_webp["export_image_format"] == "WEBP"
    assert kw_webp["export_image_quality"] == 82
    assert kw_webp["export_draco_mesh_compression_enable"] is False
    assert "export_jpeg_quality" not in kw_webp

    kw_fallback, fmt_fallback = blender_glb_script.resolve_gltf_export_kwargs(
        valid_props=base_props | {"export_jpeg_quality"},
        enum_items_by_prop={"export_image_format": ("AUTO", "JPEG")},
        out_path="out.glb",
        apply_modifiers=True,
        draco=False,
        image_format="WEBP",
        image_quality=120,
    )
    assert fmt_fallback == "JPEG"
    assert kw_fallback["export_image_format"] == "JPEG"
    assert kw_fallback["export_jpeg_quality"] == 100
    assert "export_image_quality" not in kw_fallback


def test_compute_downscale_size_preserves_aspect_ratio():
    assert blender_glb_script.compute_downscale_size(4096, 2048, 1024) == (1024, 512)
    assert blender_glb_script.compute_downscale_size(1000, 4000, 1024) == (256, 1024)
    assert blender_glb_script.compute_downscale_size(2048, 2048, 1024) == (1024, 1024)
    assert blender_glb_script.compute_downscale_size(1024, 512, 1024) is None
    assert blender_glb_script.compute_downscale_size(512, 512, 1024) is None
    assert blender_glb_script.compute_downscale_size(4096, 4096, 0) is None
    assert blender_glb_script.compute_downscale_size(5000, 1, 1024) == (1024, 1)


@dataclass
class _FakeLink:
    from_node: Any
    from_socket: Any


@dataclass
class _FakeSocket:
    name: str
    default_value: Any = None
    links: List[_FakeLink] = field(default_factory=list)

    @property
    def is_linked(self) -> bool:
        return bool(self.links)


@dataclass
class _FakeNode:
    type: str
    name: str
    inputs: List[_FakeSocket] = field(default_factory=list)
    outputs: List[_FakeSocket] = field(default_factory=list)
    label: str = ""
    is_active_output: bool = False
    image: Any = None
    node_tree: Any = None


def _connect(src_node: _FakeNode, src_sock_name: str, dst_node: _FakeNode, dst_sock_name: str) -> None:
    src_sock = next(s for s in src_node.outputs if s.name == src_sock_name)
    dst_sock = next(s for s in dst_node.inputs if s.name == dst_sock_name)
    dst_sock.links.append(_FakeLink(from_node=src_node, from_socket=src_sock))


def test_analyze_material_for_preview_detects_mmd_and_skips_principled():
    # Direct Principled BSDF (behind reroute) needs no conversion
    bsdf = _FakeNode("BSDF_PRINCIPLED", "Principled", outputs=[_FakeSocket("BSDF")])
    reroute = _FakeNode("REROUTE", "Reroute", inputs=[_FakeSocket("Input")], outputs=[_FakeSocket("Output")])
    out_p = _FakeNode("OUTPUT_MATERIAL", "Output", inputs=[_FakeSocket("Surface")], is_active_output=True)
    _connect(bsdf, "BSDF", reroute, "Input")
    _connect(reroute, "Output", out_p, "Surface")
    assert blender_glb_script.analyze_material_for_preview(SimpleNamespace(nodes=[bsdf, reroute, out_p])) is None

    # mmd_shader GROUP with Base Tex, Toon Tex, Sphere Tex, and Base Alpha
    base_img = SimpleNamespace(name="face_base.png", filepath="//face_base.png")
    toon_img = SimpleNamespace(name="toon01.bmp", filepath="//toon01.bmp")
    sph_img = SimpleNamespace(name="metal.sph", filepath="//metal.sph")

    tex_base = _FakeNode("TEX_IMAGE", "Base", outputs=[_FakeSocket("Color"), _FakeSocket("Alpha")], image=base_img)
    tex_toon = _FakeNode("TEX_IMAGE", "Toon", outputs=[_FakeSocket("Color")], image=toon_img)
    tex_sph = _FakeNode("TEX_IMAGE", "Sphere", outputs=[_FakeSocket("Color")], image=sph_img)
    mmd = _FakeNode(
        "GROUP",
        "mmd_shader",
        inputs=[
            _FakeSocket("Toon Tex"),
            _FakeSocket("Sphere Tex"),
            _FakeSocket("Base Tex"),
            _FakeSocket("Base Alpha"),
            _FakeSocket("Diffuse Color", default_value=(0.9, 0.8, 0.7, 1.0)),
        ],
        outputs=[_FakeSocket("Shader")],
    )
    out_mmd = _FakeNode("OUTPUT_MATERIAL", "Output", inputs=[_FakeSocket("Surface")], is_active_output=True)
    _connect(tex_toon, "Color", mmd, "Toon Tex")
    _connect(tex_sph, "Color", mmd, "Sphere Tex")
    _connect(tex_base, "Color", mmd, "Base Tex")
    _connect(tex_base, "Alpha", mmd, "Base Alpha")
    _connect(mmd, "Shader", out_mmd, "Surface")

    plan = blender_glb_script.analyze_material_for_preview(
        SimpleNamespace(nodes=[tex_toon, tex_sph, tex_base, mmd, out_mmd])
    )
    assert plan is not None
    assert plan["needsConversion"] is True
    assert plan["baseImage"] is base_img
    assert plan["baseNode"] is tex_base
    assert plan["alphaImage"] is base_img
    assert plan["alphaSocketName"] == "Alpha"
    assert plan["alphaFromBase"] is False

    # Mix Shader with Transparent BSDF + alpha mask
    mask_img = SimpleNamespace(name="lash_alpha.png", filepath="//lash_alpha.png")
    tex_mask = _FakeNode("TEX_IMAGE", "Mask", outputs=[_FakeSocket("Color"), _FakeSocket("Alpha")], image=mask_img)
    emission = _FakeNode("EMISSION", "Emit", inputs=[_FakeSocket("Color")], outputs=[_FakeSocket("Emission")])
    transp = _FakeNode("BSDF_TRANSPARENT", "Transp", outputs=[_FakeSocket("BSDF")])
    mix = _FakeNode(
        "MIX_SHADER",
        "Mix",
        inputs=[_FakeSocket("Fac"), _FakeSocket("Shader1"), _FakeSocket("Shader2")],
        outputs=[_FakeSocket("Shader")],
    )
    out_mix = _FakeNode("OUTPUT_MATERIAL", "Output", inputs=[_FakeSocket("Surface")], is_active_output=True)
    _connect(tex_base, "Color", emission, "Color")
    _connect(tex_mask, "Color", mix, "Fac")
    _connect(transp, "BSDF", mix, "Shader1")
    _connect(emission, "Emission", mix, "Shader2")
    _connect(mix, "Shader", out_mix, "Surface")

    mix_plan = blender_glb_script.analyze_material_for_preview(
        SimpleNamespace(nodes=[tex_base, tex_mask, emission, transp, mix, out_mix])
    )
    assert mix_plan is not None
    assert mix_plan["baseImage"] is base_img
    assert mix_plan["alphaImage"] is mask_img
    assert mix_plan["alphaSocketName"] == "Color"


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
