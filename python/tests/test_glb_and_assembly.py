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

from model_vault_worker import blender_assemble_script, blender_glb_script, blender_part_script, cli
from model_vault_worker.blend_assembly import (
    assemble_blend,
    build_assemble_blend_command,
    build_extract_part_command,
    build_verify_blend_command,
    extract_blend_part,
    parse_verify_report,
    verify_blend_reopen,
)
from model_vault_worker.blend_parts import build_index_blend_command, index_blend_parts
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


# ---------------------------------------------------------------------------
# Phase 2 tests: head/custom slots, bone merge ordering, hooks, recipes, Pass-2 verify
# ---------------------------------------------------------------------------


def test_default_slot_rules_split_head_from_body_and_custom_rules_take_priority(tmp_path: Path):
    default_rules = blender_part_script.load_slot_rules(None)
    keys = [k for k, _ in default_rules]
    assert "head" in keys
    assert "body" in keys
    assert keys.index("head") < keys.index("body")
    assert keys.index("accessory") < keys.index("head")

    # Head/face/eye split cleanly from body
    assert blender_part_script._guess_slot("AC_Body_Face", [], [], default_rules)[0] == "head"
    assert blender_part_script._guess_slot("原头_眼白", [], [], default_rules)[0] == "head"
    assert blender_part_script._guess_slot("Eyelash_L", [], [], default_rules)[0] == "head"
    assert blender_part_script._guess_slot("ハイライト", [], [], default_rules)[0] == "head"
    assert blender_part_script._guess_slot("AC_Body", [], [], default_rules)[0] == "body"
    assert blender_part_script._guess_slot("素体_皮肤", [], [], default_rules)[0] == "body"
    # accessory precedes head so eyepatch -> accessory
    assert blender_part_script._guess_slot("eyepatch_L", [], [], default_rules)[0] == "accessory"

    # Custom slots override built-ins in declared order (list format)
    custom_json = tmp_path / "slots.json"
    custom_json.write_text(
        json.dumps(
            [
                {"key": "ears", "keywords": ["cat_ear", "猫耳"], "builtin": False},
                {"key": "tail", "keywords": ["fox_tail", "尾巴"], "builtin": False},
                {"key": "stockings", "keywords": ["stocking", "丝袜"], "builtin": False},
            ],
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    loaded = blender_part_script.load_slot_rules(str(custom_json))
    assert [k for k, _ in loaded[:3]] == ["ears", "tail", "stockings"]
    assert blender_part_script._guess_slot("Cat_Ear_L", [], [], loaded)[0] == "ears"
    assert blender_part_script._guess_slot("Fox_Tail", [], [], loaded)[0] == "tail"
    assert blender_part_script._guess_slot("Black_Stocking", [], [], loaded)[0] == "stockings"
    # Omitted built-ins remain active
    assert blender_part_script._guess_slot("Face_Main", [], [], loaded)[0] == "head"
    assert blender_part_script._guess_slot("AC_Body", [], [], loaded)[0] == "body"

    # Object-wrapped {"slots": [...]} and mapping {"wings": [...]} formats both normalize cleanly
    wrapped = blender_part_script.normalize_slot_rules(
        {"slots": [{"key": "wings", "keywords": ["angel_wing"], "builtin": False}]}
    )
    assert blender_part_script._guess_slot("Angel_Wing_L", [], [], wrapped)[0] == "wings"
    mapped = blender_part_script.normalize_slot_rules({"cape": ["cape"]})
    assert blender_part_script._guess_slot("Royal_Cape", [], [], mapped)[0] == "cape"


def test_topological_sort_bones_parent_first_remap_and_cycle_guard():
    bone_names = ["HairTip", "Root", "HairMid", "Head", "HairRoot"]
    parent_map = {
        "Root": None,
        "Head": "Root",
        "HairRoot": "Head",
        "HairMid": "HairRoot",
        "HairTip": "HairMid",
    }
    ordered = blender_assemble_script.topological_sort_bones(
        bone_names, parent_map, existing_bones={"Root", "Head"}
    )
    assert ordered == ["HairRoot", "HairMid", "HairTip"]

    # With bone remap: HairRoot_src already maps to existing Head -> skipped
    remapped = blender_assemble_script.topological_sort_bones(
        ["Child", "Parent"],
        {"Parent": None, "Child": "Parent"},
        existing_bones={"Head"},
        bone_remap={"Parent": "Head"},
    )
    assert remapped == ["Child"]

    # Cycle guard: must terminate without losing bones
    cycled = blender_assemble_script.topological_sort_bones(
        ["A", "B", "C"],
        {"A": "B", "B": "A", "C": "A"},
        existing_bones=set(),
    )
    assert set(cycled) == {"A", "B", "C"}
    assert len(cycled) == 3

    # Driver data path remap
    dp = 'pose.bones["OldBone"].rotation_euler'
    assert (
        blender_assemble_script.remap_bone_data_path(dp, {"OldBone": "NewBone"})
        == 'pose.bones["NewBone"].rotation_euler'
    )


def test_hook_security_validation_and_recipe_loading(tmp_path: Path):
    hooks_dir = tmp_path / "assembly_hooks"
    hooks_dir.mkdir()
    good = hooks_dir / "post_fix_01.py"
    good.write_text("def run(ctx):\n    return {'ok': True}\n", encoding="utf-8")
    outside = tmp_path / "evil.py"
    outside.write_text("def run(ctx):\n    return {'ok': True}\n", encoding="utf-8")

    assert blender_assemble_script.validate_hook_name("post_fix_01.py") == "post_fix_01.py"
    assert blender_assemble_script.resolve_hook_path("post_fix_01.py", hooks_dir) == good.resolve()

    for bad in (
        "",
        "../evil.py",
        "..\\evil.py",
        "sub/hook.py",
        "sub\\hook.py",
        "C:evil.py",
        "hook.txt",
        "hook.py.bak",
        "bad\x00.py",
        ".hidden.py",
        "space hook.py",
        "a" * 70 + ".py",
    ):
        with pytest.raises(ValueError):
            blender_assemble_script.validate_hook_name(bad)

    with pytest.raises(ValueError):
        blender_assemble_script.resolve_hook_path("post_fix_01.py", None)
    with pytest.raises(ValueError):
        blender_assemble_script.resolve_hook_path("missing.py", hooks_dir)

    # Reject bad hook cleanly in assemble_blend wrapper without running Blender
    base = tmp_path / "base.blend"
    part = tmp_path / "part.blend"
    base.write_bytes(b"BLENDER")
    part.write_bytes(b"BLENDER")
    bad_res = assemble_blend(
        base,
        [part],
        tmp_path / "out.blend",
        recipe={"hooks": {"preMerge": "../evil.py"}},
        hooks_dir=hooks_dir,
    )
    assert bad_res["ok"] is False
    assert bad_res["errorCode"] == "INVALID_HOOK"

    # Load full AssemblyRecipeV1 JSON merging global + per-slot overrides
    recipe_path = tmp_path / "recipe.json"
    recipe_path.write_text(
        json.dumps(
            {
                "schemaVersion": 1,
                "mode": "free_compose",
                "baseSlot": "body",
                "blender": {
                    "armatureMergePolicy": "merge_incremental_bones",
                    "hideBaseObjects": ["OldHair"],
                    "boneRemapMap": {"H_Root": "Head"},
                    "preservePhysicsHelpers": True,
                    "verify": {
                        "checkDrivers": True,
                        "checkShapeKeys": True,
                        "poseTestBones": ["Head", "HairRoot"],
                        "referenceBlendPath": str(base),
                        "maxVertexDelta": 0.0005,
                    },
                },
                "slots": {
                    "outfit": {
                        "hideBaseObjects": ["OldDress", "OldHair"],
                        "boneRemapMap": {"S_L": "Skirt.L"},
                    }
                },
                "hooks": {"postMerge": "post_fix_01.py"},
            }
        ),
        encoding="utf-8",
    )
    loaded = blender_assemble_script.load_recipe_config(
        str(recipe_path), cli_hide_base_objects="ExtraHide"
    )
    assert loaded["armatureMergePolicy"] == "merge_incremental_bones"
    assert loaded["preservePhysicsHelpers"] is True
    assert loaded["hideBaseObjects"] == ["OldHair", "OldDress", "ExtraHide"]
    assert loaded["boneRemapMap"] == {"H_Root": "Head", "S_L": "Skirt.L"}
    assert loaded["hooks"]["postMerge"] == "post_fix_01.py"
    assert loaded["verify"]["poseTestBones"] == ["Head", "HairRoot"]
    assert loaded["verify"]["maxVertexDelta"] == pytest.approx(0.0005)


def test_recipe_and_verify_cli_forwarding_and_report_parsing(tmp_path: Path):
    src = tmp_path / "base.blend"
    part = tmp_path / "part.blend"
    out = tmp_path / "out.blend"
    recipe = tmp_path / "recipe.json"
    slots = tmp_path / "slots.json"
    hooks = tmp_path / "hooks"
    hooks.mkdir()
    ref = tmp_path / "ref.blend"

    # index-blend --slot-rules-json
    idx_cmd = build_index_blend_command("blender", src, slot_rules_json=slots)
    assert idx_cmd[idx_cmd.index("--slot-rules-json") + 1] == str(slots.resolve())

    # assemble-blend command builder
    asm_cmd = build_assemble_blend_command(
        "blender",
        src,
        [part],
        out,
        recipe_json=recipe,
        hooks_dir=hooks,
        armature_merge_policy="rebind_only",
        preserve_physics_helpers=True,
    )
    assert asm_cmd[asm_cmd.index("--recipe-json") + 1] == str(recipe.resolve())
    assert asm_cmd[asm_cmd.index("--hooks-dir") + 1] == str(hooks.resolve())
    assert asm_cmd[asm_cmd.index("--armature-merge-policy") + 1] == "rebind_only"
    assert "--preserve-physics-helpers" in asm_cmd

    # verify command builder
    ver_cmd = build_verify_blend_command(
        "blender",
        out,
        expect_objects=["Body", "Hair"],
        pose_check=True,
        pose_bones=["Head", "HairRoot"],
        recipe_json=recipe,
        hooks_dir=hooks,
        reference_blend=ref,
        max_vertex_delta=1e-4,
        check_drivers=True,
        check_shape_keys=True,
    )
    assert ver_cmd[ver_cmd.index("--pose-bones") + 1] == "Head,HairRoot"
    assert ver_cmd[ver_cmd.index("--reference-blend") + 1] == str(ref.resolve())
    assert ver_cmd[ver_cmd.index("--max-vertex-delta") + 1] == "0.0001"

    # CLI forwarding for index-blend, assemble-blend, and verify-assembly
    with patch("model_vault_worker.blend_parts.index_blend_parts") as mock_idx:
        mock_idx.return_value = {"ok": True}
        assert cli.main(["index-blend", "--blend", str(src), "--slot-rules-json", str(slots)]) == 0
        assert mock_idx.call_args.kwargs["slot_rules_json"] == str(slots)

    with patch("model_vault_worker.blend_assembly.assemble_blend") as mock_asm:
        mock_asm.return_value = {"ok": True}
        assert (
            cli.main(
                [
                    "assemble-blend",
                    "--base",
                    str(src),
                    "--part",
                    str(part),
                    "--out",
                    str(out),
                    "--recipe-json",
                    str(recipe),
                    "--hooks-dir",
                    str(hooks),
                    "--armature-merge-policy",
                    "merge_incremental_bones",
                    "--preserve-physics-helpers",
                ]
            )
            == 0
        )
        kw = mock_asm.call_args.kwargs
        assert kw["recipe_json"] == str(recipe)
        assert kw["hooks_dir"] == str(hooks)
        assert kw["armature_merge_policy"] == "merge_incremental_bones"
        assert kw["preserve_physics_helpers"] is True

    with patch("model_vault_worker.blend_assembly.verify_blend_reopen") as mock_ver:
        mock_ver.return_value = {"ok": True, "passed": True}
        assert (
            cli.main(
                [
                    "verify-assembly",
                    "--blend",
                    str(out),
                    "--expect-objects",
                    "Body,Hair",
                    "--pose-bones",
                    "Head,HairRoot",
                    "--reference-blend",
                    str(ref),
                    "--max-vertex-delta",
                    "0.001",
                    "--recipe-json",
                    str(recipe),
                    "--hooks-dir",
                    str(hooks),
                ]
            )
            == 0
        )
        kw = mock_ver.call_args.kwargs
        assert kw["expect_objects"] == ["Body", "Hair"]
        assert kw["pose_bones"] == ["Head", "HairRoot"]
        assert kw["reference_blend"] == str(ref)
        assert kw["max_vertex_delta"] == pytest.approx(0.001)
        assert kw["recipe_json"] == str(recipe)
        assert kw["hooks_dir"] == str(hooks)

    # parse_verify_report normalizes full AssemblyConsistencyReport
    norm = parse_verify_report(
        {
            "ok": True,
            "passed": True,
            "engine": "blender-consistency-v1",
            "summary": {"meshCount": 2, "totalVertices": 12, "totalBones": 5},
            "meshStats": [{"objectName": "Body", "vertexCount": 8}],
            "driversChecked": 3,
            "brokenDrivers": [],
            "shapeKeyErrors": [],
            "poseChecks": [{"boneName": "Head", "passed": True}],
            "referenceParity": {"maxVertexDelta": 0.0, "mismatches": []},
            "warnings": [],
        }
    )
    assert norm["passed"] is True
    assert norm["summary"]["meshCount"] == 2
    assert norm["summary"]["totalVertices"] == 12
    assert norm["summary"]["totalBones"] == 5
    assert norm["driversChecked"] == 3
    assert norm["brokenDrivers"] == []
    assert norm["shapeKeyErrors"] == []
    assert norm["poseChecks"][0]["boneName"] == "Head"
    assert norm["referenceParity"]["maxVertexDelta"] == 0.0


def test_real_blender_incremental_bone_merge_hooks_verify_and_parity(tmp_path: Path):
    exe = find_blender_executable()
    if not exe:
        pytest.skip("Blender required")

    def run_bl(code: str, *files: Path) -> None:
        subprocess.run(
            [
                exe,
                "-b",
                "--factory-startup",
                "--disable-autoexec",
                *map(str, files),
                "--python-exit-code",
                "1",
                "--python-expr",
                code,
            ],
            cwd=tmp_path,
            check=True,
            capture_output=True,
            timeout=90,
        )

    # Create tiny base.blend (Body + Rig with Root -> Spine -> Head) and hair_part.blend
    # (HairMesh + HairRig with Root, Head + extra chain HairRoot -> HairMid -> HairTip,
    #  pose bone properties, constraint, bone collection, driver, and physics helper)
    run_bl(
        """
import bpy, os
from mathutils import Vector

bpy.ops.wm.read_factory_settings(use_empty=True)

# --- base.blend ---
bpy.ops.mesh.primitive_cube_add(size=1.0, location=(0, 0, 1))
body = bpy.context.object
body.name = 'Body'
body.data.uv_layers.new(name='UVMap')

bpy.ops.mesh.primitive_plane_add(size=0.5, location=(0, 0, 1.8))
old_hair = bpy.context.object
old_hair.name = 'OldHair'

bpy.ops.object.armature_add(location=(0, 0, 0))
rig = bpy.context.object
rig.name = 'BaseRig'
bpy.ops.object.mode_set(mode='EDIT')
ebs = rig.data.edit_bones
ebs[0].name = 'Root'
ebs[0].head = Vector((0, 0, 0))
ebs[0].tail = Vector((0, 0, 0.8))
spine = ebs.new('Spine')
spine.head = Vector((0, 0, 0.8))
spine.tail = Vector((0, 0, 1.5))
spine.parent = ebs['Root']
spine.use_connect = True
head = ebs.new('Head')
head.head = Vector((0, 0, 1.5))
head.tail = Vector((0, 0, 2.0))
head.parent = spine
head.use_connect = True
bpy.ops.object.mode_set(mode='OBJECT')

if hasattr(rig.data, 'collections'):
    bc = rig.data.collections.new('BodyCols')
    bc.assign(rig.data.bones['Root'])

body.parent = rig
mod = body.modifiers.new('Armature', 'ARMATURE')
mod.object = rig
vg = body.vertex_groups.new(name='Spine')
vg.add([v.index for v in body.data.vertices], 1.0, 'REPLACE')
body.shape_key_add(name='Basis')
sk = body.shape_key_add(name='Breath')
sk.data[0].co.z += 0.05

bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath('base.blend'), copy=True)

# --- hair_part.blend ---
bpy.ops.wm.read_factory_settings(use_empty=True)

bpy.ops.object.armature_add(location=(0, 0, 0))
hrig = bpy.context.object
hrig.name = 'HairRig'
bpy.ops.object.mode_set(mode='EDIT')
hbs = hrig.data.edit_bones
hbs[0].name = 'Root'
hbs[0].head = Vector((0, 0, 0))
hbs[0].tail = Vector((0, 0, 0.8))
hhead = hbs.new('Head')
hhead.head = Vector((0, 0, 1.5))
hhead.tail = Vector((0, 0, 2.0))
hhead.parent = hbs['Root']
hroot = hbs.new('HairRoot')
hroot.head = Vector((0, 0.2, 2.0))
hroot.tail = Vector((0, 0.2, 1.7))
hroot.parent = hhead
hmid = hbs.new('HairMid')
hmid.head = Vector((0, 0.2, 1.7))
hmid.tail = Vector((0, 0.2, 1.4))
hmid.parent = hroot
hmid.use_connect = True
htip = hbs.new('HairTip')
htip.head = Vector((0, 0.2, 1.4))
htip.tail = Vector((0, 0.2, 1.1))
htip.parent = hmid
htip.use_connect = True
bpy.ops.object.mode_set(mode='OBJECT')

if hasattr(hrig.data, 'collections'):
    hbc = hrig.data.collections.new('HairCols')
    for bn in ('HairRoot', 'HairMid', 'HairTip'):
        hbc.assign(hrig.data.bones[bn])

pb_mid = hrig.pose.bones['HairMid']
pb_mid.rotation_mode = 'XYZ'
pb_mid.lock_location = (True, False, True)
con = pb_mid.constraints.new('COPY_ROTATION')
con.name = 'FollowHairRoot'
con.target = hrig
con.subtarget = 'HairRoot'
con.influence = 0.5

bpy.ops.mesh.primitive_plane_add(size=0.4, location=(0, 0.2, 1.5))
hair = bpy.context.object
hair.name = 'HairMesh'
hair.data.uv_layers.new(name='UVMap')
hair.parent = hrig
hmod = hair.modifiers.new('Armature', 'ARMATURE')
hmod.object = hrig
hvg = hair.vertex_groups.new(name='HairTip')
hvg.add([v.index for v in hair.data.vertices], 1.0, 'REPLACE')

hair.shape_key_add(name='Basis')
flow = hair.shape_key_add(name='Flow')
flow.data[0].co.y += 0.1
drv = flow.driver_add('value').driver
drv.type = 'AVERAGE'
var = drv.variables.new()
var.name = 'tip_x'
var.type = 'TRANSFORMS'
t = var.targets[0]
t.id = hrig
t.bone_target = 'HairTip'
t.transform_type = 'ROT_X'
t.transform_space = 'LOCAL_SPACE'

# Physics helper mesh
bpy.ops.mesh.primitive_cube_add(size=0.1, location=(0, 0.2, 1.3))
rb = bpy.context.object
rb.name = 'Hair_RB_01'
rb['mmd_type'] = 'RIGID_BODY'
rb.parent = hrig
rb.parent_bone = 'HairTip'

bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath('hair_part.blend'), copy=True)

# --- broken_driver.blend (for Pass-2 driver failure test) ---
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.mesh.primitive_cube_add(size=1.0)
c = bpy.context.object
c.name = 'BrokenCube'
c.shape_key_add(name='Basis')
sk_b = c.shape_key_add(name='Test')
bpy.ops.object.armature_add()
ar = bpy.context.object
ar.name = 'Rig'
bd = sk_b.driver_add('value').driver
bd.type = 'AVERAGE'
bv = bd.variables.new()
bv.type = 'TRANSFORMS'
bv.targets[0].id = ar
bv.targets[0].bone_target = 'DOES_NOT_EXIST'
bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath('broken_driver.blend'), copy=True)

# --- custom_slots.blend (for index-blend --slot-rules-json test) ---
bpy.ops.wm.read_factory_settings(use_empty=True)
for nm in ('CatEars_L', 'AC_Face_Main', 'AC_Body'):
    bpy.ops.mesh.primitive_plane_add(size=0.2)
    bpy.context.object.name = nm
bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath('custom_slots.blend'), copy=True)
"""
    )

    hooks_dir = tmp_path / "hooks"
    hooks_dir.mkdir()
    (hooks_dir / "tag_assembled.py").write_text(
        "def run(ctx):\n"
        "    return {'ok': True, 'warnings': [f'hook saw {len(ctx.get(\"mergedBoneNames\", []))} merged bones']}\n",
        encoding="utf-8",
    )

    recipe = {
        "schemaVersion": 1,
        "mode": "free_compose",
        "baseSlot": "body",
        "blender": {
            "armatureMergePolicy": "merge_incremental_bones",
            "hideBaseObjects": ["OldHair"],
            "preservePhysicsHelpers": True,
            "verify": {
                "checkDrivers": True,
                "checkShapeKeys": True,
                "poseTestBones": ["Head", "HairRoot", "HairTip"],
            },
        },
        "hooks": {
            "postMerge": "tag_assembled.py",
        },
    }

    base = tmp_path / "base.blend"
    part = tmp_path / "hair_part.blend"
    out = tmp_path / "assembled.blend"
    before_base = (base.stat().st_mtime_ns, base.stat().st_size)
    before_part = (part.stat().st_mtime_ns, part.stat().st_size)

    res = assemble_blend(
        base,
        [part],
        out,
        recipe=recipe,
        hooks_dir=hooks_dir,
        blender_exe=exe,
    )
    assert res["ok"] is True, res
    assert res["verified"] is True, res
    assert res["armatureMergePolicy"] == "merge_incremental_bones"
    assert res["mergedBoneCount"] == 3
    assert res["mergedBoneNames"] == ["HairRoot", "HairMid", "HairTip"]
    assert res["mergedConstraintCount"] >= 1
    assert res["retargetedDriverCount"] >= 1
    assert res["hiddenBaseObjects"] == ["OldHair"]
    assert "Hair_RB_01" in res["preservedPhysicsHelpers"]
    assert any("hook saw 3 merged bones" in w for w in res["warnings"])

    ver = res["verification"]
    assert ver["passed"] is True, ver
    assert ver["engine"] == "blender-consistency-v1"
    assert ver["driversChecked"] >= 1
    assert ver["brokenDrivers"] == []
    assert ver["shapeKeyErrors"] == []
    assert [pc["boneName"] for pc in ver["poseChecks"]] == ["Head", "HairRoot", "HairTip"]
    assert all(pc["passed"] for pc in ver["poseChecks"])
    assert ver["summary"]["totalBones"] == 6

    # Inspect merged armature internals directly in Blender
    run_bl(
        """
import bpy
rig = bpy.data.objects['BaseRig']
assert set(b.name for b in rig.data.bones) == {'Root', 'Spine', 'Head', 'HairRoot', 'HairMid', 'HairTip'}
assert rig.data.bones['HairRoot'].parent.name == 'Head'
assert rig.data.bones['HairMid'].parent.name == 'HairRoot'
assert rig.data.bones['HairMid'].use_connect is True
assert rig.data.bones['HairTip'].parent.name == 'HairMid'
assert rig.data.bones['HairTip'].use_connect is True
if hasattr(rig.data, 'collections'):
    assert 'HairCols' in rig.data.collections
    hair_col_bones = {b.name for b in rig.data.collections['HairCols'].bones}
    assert hair_col_bones == {'HairRoot', 'HairMid', 'HairTip'}

pb_mid = rig.pose.bones['HairMid']
assert pb_mid.rotation_mode == 'XYZ'
assert tuple(pb_mid.lock_location) == (True, False, True)
con = pb_mid.constraints['FollowHairRoot']
assert con.target == rig
assert con.subtarget == 'HairRoot'
assert abs(con.influence - 0.5) < 1e-5

# Physics helper preserved and reparented onto BaseRig
rb = bpy.data.objects['Hair_RB_01']
assert rb.parent == rig
assert rb.parent_bone == 'HairTip'
assert any(c.name == 'MV_AssembledPhysics' for c in rb.users_collection)

# Driver on HairMesh shape key Flow is retargeted to BaseRig / HairTip and evaluates live
hair = bpy.data.objects['HairMesh']
drv = hair.data.shape_keys.animation_data.drivers[0].driver
assert drv.variables[0].targets[0].id == rig
assert drv.variables[0].targets[0].bone_target == 'HairTip'
rig.pose.bones['HairTip'].rotation_mode = 'XYZ'
rig.pose.bones['HairTip'].rotation_euler.x = 0.42
bpy.context.view_layer.update()
assert abs(hair.data.shape_keys.key_blocks['Flow'].value - 0.42) < 1e-4

# OldHair hidden cleanly
assert bpy.data.objects['OldHair'].hide_viewport is True
assert bpy.data.objects['OldHair'].hide_render is True
""",
        out,
    )

    # Pass-2 self-parity check (same file path) passes cleanly without ValueError
    parity_self = verify_blend_reopen(
        out,
        reference_blend=out,
        max_vertex_delta=1e-4,
        pose_bones=["Head", "HairTip"],
        blender_exe=exe,
    )
    assert parity_self["passed"] is True, parity_self
    assert parity_self["referenceParity"]["maxVertexDelta"] == 0.0
    assert parity_self["referenceParity"]["mismatches"] == []

    # Pass-2 parity check against a distinct copy runs libraries.load() end-to-end
    import shutil

    out_copy = tmp_path / "assembled_ref_copy.blend"
    shutil.copy2(out, out_copy)
    parity_ok = verify_blend_reopen(
        out,
        reference_blend=out_copy,
        max_vertex_delta=1e-4,
        pose_bones=["Head", "HairTip"],
        blender_exe=exe,
    )
    assert parity_ok["passed"] is True, parity_ok
    assert parity_ok["referenceParity"]["vertexCountMatch"] is True
    assert parity_ok["referenceParity"]["topologyMatch"] is True
    assert parity_ok["referenceParity"]["uvMatch"] is True
    assert parity_ok["referenceParity"]["weightMatch"] is True
    assert parity_ok["referenceParity"]["shapeKeyMatch"] is True
    assert parity_ok["referenceParity"]["driverMatch"] is True
    assert parity_ok["referenceParity"]["maxVertexDelta"] == 0.0
    assert parity_ok["referenceParity"]["mismatches"] == []

    # Pass-2 parity check against a modified reference flags vertex delta mismatch
    out_diff = tmp_path / "assembled_ref_diff.blend"
    shutil.copy2(out, out_diff)
    run_bl(
        """
import bpy
bpy.data.objects['HairMesh'].data.vertices[0].co.z += 0.05
bpy.ops.wm.save_as_mainfile()
""",
        out_diff,
    )
    parity_bad = verify_blend_reopen(
        out,
        reference_blend=out_diff,
        max_vertex_delta=1e-4,
        pose_check=False,
        blender_exe=exe,
    )
    assert parity_bad["passed"] is False, parity_bad
    assert parity_bad["referenceParity"]["vertexCountMatch"] is False
    assert parity_bad["referenceParity"]["maxVertexDelta"] > 0.01
    assert parity_bad["referenceParity"]["mismatches"]

    # Broken driver detection flags missing bone target
    broken = verify_blend_reopen(
        tmp_path / "broken_driver.blend",
        pose_check=False,
        blender_exe=exe,
    )
    assert broken["passed"] is False, broken
    assert broken["driversChecked"] == 1
    assert len(broken["brokenDrivers"]) == 1
    assert "DOES_NOT_EXIST" in broken["brokenDrivers"][0]["reason"]

    # Custom slot rules in real Blender index-blend
    slot_rules_file = tmp_path / "custom_slots.json"
    slot_rules_file.write_text(
        json.dumps([{"key": "ears", "keywords": ["catears"], "builtin": False}]),
        encoding="utf-8",
    )
    idx_res = index_blend_parts(
        tmp_path / "custom_slots.blend",
        blender_exe=exe,
        slot_rules_json=slot_rules_file,
    )
    assert idx_res["ok"] is True, idx_res
    slots_by_name = {p["objectName"]: p["slotGuess"] for p in idx_res["parts"]}
    assert slots_by_name["CatEars_L"] == "ears"
    assert slots_by_name["AC_Face_Main"] == "head"
    assert slots_by_name["AC_Body"] == "body"

    # Source .blend files remain untouched
    assert (base.stat().st_mtime_ns, base.stat().st_size) == before_base
    assert (part.stat().st_mtime_ns, part.stat().st_size) == before_part


# ---------------------------------------------------------------------------
# Wave A tests: Gap 4.1 keywords, Gap 1.1 physics extract, Gap 1.2 merge/prune
# ---------------------------------------------------------------------------


def test_refined_slot_keywords_anchorage_regression():
    rules = blender_part_script.load_slot_rules(None)
    keys = [k for k, _ in rules]
    assert keys.index("accessory") < keys.index("body")
    assert keys.index("head") < keys.index("body")

    # Body compounds & anatomy (must NOT fall into head due to bare "头")
    for name in (
        "AC_乳头",
        "AC_肩头",
        "AC_指头",
        "AC_脚趾",
        "AC_脚趾甲",
        "AC_骨头",
        "AC_锁骨",
        "AC_躯干",
        "AC_体毛",
        "AC_局部结构",
        "AC_腰",
        "AC_臀",
        "AC_背",
        "AC_腹",
    ):
        slot, _ = blender_part_script._guess_slot(name, [], [], rules)
        assert slot == "body", f"Expected 'body' for {name!r}, got {slot!r}"

    # Head materials & compounds
    for name in (
        "AC_头部",
        "AC_头模",
        "AC_头皮",
        "AC_头顶修补",
        "AC_素头",
        "AC_裸头",
        "AC_头骨",
        "AC_含泪",
        "AC_泪痕",
        "AC_潮红",
        "AC_浅绯",
        "AC_红晕",
        "AC_頬",
        "AC_まつげ",
        "AC_まゆ",
        "原头_脸",
    ):
        slot, _ = blender_part_script._guess_slot(name, [], [], rules)
        assert slot == "head", f"Expected 'head' for {name!r}, got {slot!r}"

    # Accessory must beat body's "腰"
    for name in ("腰_金飾", "帯_腰封织网", "飾_胸针", "腰封_前"):
        slot, _ = blender_part_script._guess_slot(name, [], [], rules)
        assert slot == "accessory", f"Expected 'accessory' for {name!r}, got {slot!r}"


def test_protected_core_bones_and_prune_recipe_cli_forwarding(tmp_path: Path):
    assert len(blender_assemble_script.PROTECTED_CORE_BONES) > 30
    for core_bone in (
        "全ての親",
        "センター",
        "グルーブ",
        "腰",
        "下半身",
        "上半身",
        "上半身2",
        "首",
        "頭",
        "両目",
        "左目",
        "右目",
        "左肩",
        "右腕",
        "左腕捩",
        "左ひじ",
        "左手首",
        "左足",
        "右ひざ",
        "左足首",
        "左足先EX",
        "左つま先",
        "つま先.L",
        "つま先.R",
        "操作中心",
        "左足ＩＫ",
        "右足IK",
        "左親指１",
        "右人指２",
        "左中指３",
        "右薬指１",
        "左小指２",
        "root",
        "Hips",
        "pelvis",
        "spine.001",
        "chest",
        "neck",
        "head",
        "shoulder.L",
        "upper_arm.R",
        "forearm.L",
        "hand.R",
        "thigh.L",
        "shin.R",
        "foot.L",
        "toe.R",
    ):
        assert blender_assemble_script.is_protected_core_bone(core_bone), f"Expected protected: {core_bone}"

    for dynamic_bone in (
        "TwinTail_L_01",
        "TwinTail_R_02",
        "LongHair_01",
        "HairRoot",
        "Head_Hair_01",
        "頭髪_01",
        "前髪_1",
        "後髪_02",
        "Skirt_0_0",
        "Ribbon_L_1",
    ):
        assert not blender_assemble_script.is_protected_core_bone(dynamic_bone), f"Should NOT be protected: {dynamic_bone}"

    # Recipe defaults & effectivePruneOrphanPhysics
    r_default = blender_assemble_script.load_recipe_config(None)
    assert r_default["pruneUnusedBones"] is False
    assert r_default["pruneOrphanPhysicsHelpers"] is None
    assert r_default["effectivePruneOrphanPhysics"] is False

    r_hide = blender_assemble_script.load_recipe_config(None, cli_hide_base_objects="OldHair")
    assert r_hide["pruneUnusedBones"] is False
    assert r_hide["effectivePruneOrphanPhysics"] is True

    r_hide_no_orphan = blender_assemble_script.load_recipe_config(
        None,
        cli_hide_base_objects="OldHair",
        cli_prune_orphan_physics_helpers=False,
    )
    assert r_hide_no_orphan["effectivePruneOrphanPhysics"] is False

    r_prune_bones = blender_assemble_script.load_recipe_config(None, cli_prune_unused_bones=True)
    assert r_prune_bones["pruneUnusedBones"] is True
    assert r_prune_bones["effectivePruneOrphanPhysics"] is True

    # Command builder & CLI forwarding
    src = tmp_path / "src.blend"
    part = tmp_path / "part.blend"
    out = tmp_path / "out.blend"

    ext_cmd_default = build_extract_part_command("blender", src, part, objects=["Hair"])
    assert "--no-physics-helpers" not in ext_cmd_default
    ext_cmd_no_phys = build_extract_part_command(
        "blender", src, part, objects=["Hair"], include_physics_helpers=False
    )
    assert "--no-physics-helpers" in ext_cmd_no_phys

    asm_cmd = build_assemble_blend_command(
        "blender",
        src,
        [part],
        out,
        prune_unused_bones=True,
        prune_orphan_physics_helpers=False,
    )
    assert "--prune-unused-bones" in asm_cmd
    assert "--no-prune-orphan-physics" in asm_cmd
    assert "--prune-orphan-physics" not in asm_cmd

    asm_cmd_true = build_assemble_blend_command(
        "blender", src, [part], out, prune_orphan_physics_helpers=True
    )
    assert "--prune-orphan-physics" in asm_cmd_true

    with patch("model_vault_worker.blend_assembly.extract_blend_part") as mock_ext:
        mock_ext.return_value = {"ok": True}
        assert (
            cli.main(
                [
                    "extract-blend-part",
                    "--blend",
                    str(src),
                    "--out",
                    str(part),
                    "--objects",
                    "Hair",
                    "--no-physics-helpers",
                ]
            )
            == 0
        )
        assert mock_ext.call_args.kwargs["include_physics_helpers"] is False

    with patch("model_vault_worker.blend_assembly.assemble_blend") as mock_asm:
        mock_asm.return_value = {"ok": True}
        assert (
            cli.main(
                [
                    "assemble-blend",
                    "--base",
                    str(src),
                    "--part",
                    str(part),
                    "--out",
                    str(out),
                    "--prune-unused-bones",
                    "--prune-orphan-physics",
                ]
            )
            == 0
        )
        assert mock_asm.call_args.kwargs["prune_unused_bones"] is True
        assert mock_asm.call_args.kwargs["prune_orphan_physics_helpers"] is True


def test_real_blender_physics_extract_merge_dedup_and_prune(tmp_path: Path):
    exe = find_blender_executable()
    if not exe:
        pytest.skip("Blender required")

    def run_bl(code: str, *files: Path) -> None:
        subprocess.run(
            [
                exe,
                "-b",
                "--factory-startup",
                "--disable-autoexec",
                *map(str, files),
                "--python-exit-code",
                "1",
                "--python-expr",
                code,
            ],
            cwd=tmp_path,
            check=True,
            capture_output=True,
            timeout=90,
        )

    # Build base.blend (core + TwinTail bones/RBs/Joints + driver on pruned bone + Head_RB collider)
    # and source_hair.blend (core + LongHair bones/RBs/Joints attached to Head_RB + unrelated Earring physics)
    run_bl(
        """
import bpy, os
from mathutils import Vector

def make_core_rig(name):
    bpy.ops.object.armature_add(location=(0, 0, 0))
    rig = bpy.context.object
    rig.name = name
    bpy.ops.object.mode_set(mode='EDIT')
    ebs = rig.data.edit_bones
    ebs[0].name = '全ての親'
    ebs[0].head = Vector((0, 0, 0))
    ebs[0].tail = Vector((0, 0, 0.2))
    center = ebs.new('センター')
    center.head = Vector((0, 0, 0.2))
    center.tail = Vector((0, 0, 0.8))
    center.parent = ebs['全ての親']
    upper = ebs.new('上半身')
    upper.head = Vector((0, 0, 0.8))
    upper.tail = Vector((0, 0, 1.4))
    upper.parent = center
    neck = ebs.new('首')
    neck.head = Vector((0, 0, 1.4))
    neck.tail = Vector((0, 0, 1.55))
    neck.parent = upper
    head = ebs.new('頭')
    head.head = Vector((0, 0, 1.55))
    head.tail = Vector((0, 0, 1.85))
    head.parent = neck
    bpy.ops.object.mode_set(mode='OBJECT')
    return rig

def make_empty(name, parent=None):
    e = bpy.data.objects.new(name, None)
    bpy.context.scene.collection.objects.link(e)
    if parent is not None:
        e.parent = parent
    return e

def make_rb(name, bone_name, loc, container, kinematic=False):
    bpy.ops.mesh.primitive_cube_add(size=0.1, location=loc)
    obj = bpy.context.object
    obj.name = name
    bpy.ops.rigidbody.object_add()
    obj.rigid_body.type = 'PASSIVE' if kinematic else 'ACTIVE'
    obj['mmd_type'] = 'RIGID_BODY'
    obj['mmd_rigid'] = {'bone': bone_name, 'type': 0 if kinematic else 1}
    obj.parent = container
    return obj

def make_joint(name, o1, o2, loc, container):
    e = bpy.data.objects.new(name, None)
    e.location = loc
    bpy.context.scene.collection.objects.link(e)
    bpy.context.view_layer.objects.active = e
    bpy.ops.rigidbody.constraint_add(type='GENERIC_SPRING')
    e.rigid_body_constraint.object1 = o1
    e.rigid_body_constraint.object2 = o2
    e['mmd_type'] = 'JOINT'
    e.parent = container
    return e

# --- base.blend ---
bpy.ops.wm.read_factory_settings(use_empty=True)
rig = make_core_rig('CharRig')
bpy.ops.object.mode_set(mode='EDIT')
ebs = rig.data.edit_bones
tt1 = ebs.new('TwinTail_L_01')
tt1.head = Vector((0.2, 0.0, 1.75))
tt1.tail = Vector((0.3, 0.0, 1.45))
tt1.parent = ebs['頭']
tt2 = ebs.new('TwinTail_L_02')
tt2.head = Vector((0.3, 0.0, 1.45))
tt2.tail = Vector((0.35, 0.0, 1.15))
tt2.parent = tt1
bpy.ops.object.mode_set(mode='OBJECT')

# Add a driver on CharRig targeting/owned by TwinTail_L_02 so pruning must drop it cleanly
drv = rig.pose.bones['TwinTail_L_02'].driver_add('rotation_euler', 0).driver
drv.type = 'AVERAGE'
dv = drv.variables.new()
dv.type = 'TRANSFORMS'
dv.targets[0].id = rig
dv.targets[0].bone_target = 'TwinTail_L_01'

bpy.ops.mesh.primitive_cube_add(size=0.6, location=(0, 0, 1.1))
body = bpy.context.object
body.name = 'BodyMesh'
body.parent = rig
body.modifiers.new('Armature', 'ARMATURE').object = rig
bvg = body.vertex_groups.new(name='上半身')
bvg.add([v.index for v in body.data.vertices], 1.0, 'REPLACE')

bpy.ops.mesh.primitive_plane_add(size=0.3, location=(0.25, 0, 1.45))
old_tt = bpy.context.object
old_tt.name = 'OldTwinTailMesh'
old_tt.parent = rig
old_tt.modifiers.new('Armature', 'ARMATURE').object = rig
tvg1 = old_tt.vertex_groups.new(name='TwinTail_L_01')
tvg1.add([0, 1], 1.0, 'REPLACE')
tvg2 = old_tt.vertex_groups.new(name='TwinTail_L_02')
tvg2.add([2, 3], 1.0, 'REPLACE')

rb_col = make_empty('rigidbodies')
j_col = make_empty('joints')
head_rb = make_rb('Head_RB', '頭', (0, 0, 1.7), rb_col, kinematic=True)
tt_rb = make_rb('TwinTail_RB_01', 'TwinTail_L_01', (0.25, 0, 1.55), rb_col, kinematic=False)
make_joint('TwinTail_J_01', head_rb, tt_rb, (0.2, 0, 1.7), j_col)

bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath('base.blend'), copy=True)

# --- source_hair.blend ---
bpy.ops.wm.read_factory_settings(use_empty=True)
srig = make_core_rig('CharRig')
bpy.ops.object.mode_set(mode='EDIT')
ebs = srig.data.edit_bones
lh1 = ebs.new('LongHair_01')
lh1.head = Vector((0, 0.15, 1.75))
lh1.tail = Vector((0, 0.2, 1.4))
lh1.parent = ebs['頭']
lh2 = ebs.new('LongHair_02')
lh2.head = Vector((0, 0.2, 1.4))
lh2.tail = Vector((0, 0.25, 1.05))
lh2.parent = lh1
ear_b = ebs.new('Earring_L')
ear_b.head = Vector((0.15, 0, 1.65))
ear_b.tail = Vector((0.15, 0, 1.55))
ear_b.parent = ebs['頭']
bpy.ops.object.mode_set(mode='OBJECT')

bpy.ops.mesh.primitive_plane_add(size=0.4, location=(0, 0.2, 1.4))
lh_mesh = bpy.context.object
lh_mesh.name = 'LongHairMesh'
lh_mesh.parent = srig
lh_mesh.modifiers.new('Armature', 'ARMATURE').object = srig
lvg1 = lh_mesh.vertex_groups.new(name='LongHair_01')
# The terminal bone participates in physics but has no vertex weights.
lvg1.add([0, 1, 2, 3], 1.0, 'REPLACE')

s_rb_col = make_empty('rigidbodies')
s_j_col = make_empty('joints')
s_head_rb = make_rb('Head_RB', '頭', (0, 0, 1.7), s_rb_col, kinematic=True)
lh_rb1 = make_rb('LongHair_RB_01', 'LongHair_01', (0, 0.18, 1.55), s_rb_col, kinematic=False)
lh_rb2 = make_rb('LongHair_RB_02', 'LongHair_02', (0, 0.22, 1.2), s_rb_col, kinematic=False)
make_joint('LongHair_J_01', s_head_rb, lh_rb1, (0, 0.15, 1.7), s_j_col)
make_joint('LongHair_J_02', lh_rb1, lh_rb2, (0, 0.2, 1.4), s_j_col)

# Unrelated earring physics sharing Head_RB: MUST NOT be pulled into LongHair extraction!
ear_rb = make_rb('Earring_RB_01', 'Earring_L', (0.15, 0, 1.6), s_rb_col, kinematic=False)
make_joint('Earring_J_01', s_head_rb, ear_rb, (0.15, 0, 1.65), s_j_col)

bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath('source_hair.blend'), copy=True)
"""
    )

    base = tmp_path / "base.blend"
    src_hair = tmp_path / "source_hair.blend"
    part_hair = tmp_path / "long_hair_part.blend"
    part_no_phys = tmp_path / "long_hair_no_phys.blend"
    assembled = tmp_path / "assembled_hair.blend"

    # L2 extract with --no-physics-helpers
    ext_off = extract_blend_part(
        src_hair,
        part_no_phys,
        ["LongHairMesh"],
        include_physics_helpers=False,
        blender_exe=exe,
    )
    assert ext_off["ok"] is True, ext_off
    assert ext_off["extractedPhysicsHelperCount"] == 0
    assert ext_off["extractedMeshes"] == ["LongHairMesh"]

    # L2 extract default (includes physics helpers + boundary RB)
    ext = extract_blend_part(
        src_hair,
        part_hair,
        ["LongHairMesh"],
        blender_exe=exe,
    )
    assert ext["ok"] is True, ext
    assert ext["verified"] is True, ext
    assert ext["extractedMeshes"] == ["LongHairMesh"]
    assert ext["extractedPhysicsHelperCount"] == 5, ext
    assert set(ext["extractedPhysicsHelpers"]) == {
        "Head_RB",
        "LongHair_RB_01",
        "LongHair_RB_02",
        "LongHair_J_01",
        "LongHair_J_02",
    }
    assert ext["boundaryRigidCount"] == 1
    assert ext["boundaryRigids"] == ["Head_RB"]

    # Verify extracted part internals: Head_RB tagged _mv_boundary_rigid = 1, zero dangling joints
    run_bl(
        """
import bpy
assert 'Earring_RB_01' not in bpy.data.objects
assert 'Earring_J_01' not in bpy.data.objects
assert bpy.data.objects['Head_RB'].get('_mv_boundary_rigid') == 1
for jname in ('LongHair_J_01', 'LongHair_J_02'):
    rbc = bpy.data.objects[jname].rigid_body_constraint
    assert rbc.object1 is not None and rbc.object2 is not None, jname
assert bpy.data.objects['LongHair_J_01'].rigid_body_constraint.object1 == bpy.data.objects['Head_RB']
""",
        part_hair,
    )

    # L3 assemble: hide OldTwinTailMesh + pruneUnusedBones=True (auto-merges physics because base has physics!)
    asm = assemble_blend(
        base,
        [part_hair],
        assembled,
        hide_base_objects=["OldTwinTailMesh"],
        prune_unused_bones=True,
        blender_exe=exe,
    )
    assert asm["ok"] is True, asm
    assert asm["verified"] is True, asm
    assert asm["prunedBoneCount"] == 3, asm
    assert set(asm["prunedBoneNames"]) == {"TwinTail_L_01", "TwinTail_L_02", "Earring_L"}
    assert asm["prunedPhysicsHelperCount"] == 2, asm
    assert set(asm["prunedPhysicsHelperNames"]) == {"TwinTail_RB_01", "TwinTail_J_01"}
    assert {"LongHair_01", "LongHair_02"}.issubset(set(asm["mergedBoneNames"]))

    ver = asm["verification"]
    assert ver["passed"] is True, ver
    assert ver["brokenDrivers"] == [], ver

    # Verify final assembled scene: boundary Head_RB deduplicated, LongHair_J_01 -> base Head_RB, zero dangling joints
    run_bl(
        """
import bpy
rig = bpy.data.objects['CharRig']
bones = {b.name for b in rig.data.bones}
assert '頭' in bones
assert 'LongHair_01' in bones and 'LongHair_02' in bones
assert 'TwinTail_L_01' not in bones and 'TwinTail_L_02' not in bones
assert 'TwinTail_RB_01' not in bpy.data.objects
assert 'TwinTail_J_01' not in bpy.data.objects

head_rbs = [o for o in bpy.data.objects if o.name.startswith('Head_RB')]
assert len(head_rbs) == 1, head_rbs
head_rb = head_rbs[0]
assert head_rb.name == 'Head_RB'

j1 = bpy.data.objects['LongHair_J_01']
j2 = bpy.data.objects['LongHair_J_02']
assert j1.rigid_body_constraint.object1 == head_rb
assert j1.rigid_body_constraint.object2 == bpy.data.objects['LongHair_RB_01']
assert j2.rigid_body_constraint.object1 == bpy.data.objects['LongHair_RB_01']
assert j2.rigid_body_constraint.object2 == bpy.data.objects['LongHair_RB_02']

# Zero dangling joints anywhere
for obj in bpy.data.objects:
    if obj.rigid_body_constraint is not None:
        assert obj.rigid_body_constraint.object1 is not None, obj.name
        assert obj.rigid_body_constraint.object2 is not None, obj.name

# Parented into base rigidbodies/joints containers
assert bpy.data.objects['LongHair_RB_01'].parent == bpy.data.objects['rigidbodies']
assert j1.parent == bpy.data.objects['joints']

# Registered in scene.rigidbody_world so Bullet physics simulates merged RBs/Joints
assert 'LongHair_RB_01' in bpy.context.scene.objects
assert 'LongHair_J_01' in bpy.context.scene.objects
rbw = bpy.context.scene.rigidbody_world
assert rbw is not None
assert rbw.collection is not None
assert rbw.constraints is not None
assert 'Head_RB' in rbw.collection.objects
assert 'LongHair_RB_01' in rbw.collection.objects
assert 'LongHair_RB_02' in rbw.collection.objects
assert 'LongHair_J_01' in rbw.constraints.objects
assert 'LongHair_J_02' in rbw.constraints.objects
assert 'TwinTail_RB_01' not in rbw.collection.objects
assert 'TwinTail_J_01' not in rbw.constraints.objects
""",
        assembled,
    )
