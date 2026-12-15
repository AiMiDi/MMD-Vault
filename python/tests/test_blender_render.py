"""Unit and read-only integration tests for `blender_render.py`."""

from __future__ import annotations

import subprocess
from pathlib import Path
from unittest import mock

import pytest

from model_vault_worker.blend_thumb import HAS_PILLOW
from model_vault_worker.blender_render import (
    SCRIPT_PATH,
    build_blender_command,
    find_blender_executable,
    render_blend_thumbnail,
)

if HAS_PILLOW:
    from PIL import Image  # type: ignore

REAL_BLEND_53 = Path(r"f:\blender\睡衣皮肤版\04_头饰与发型\04_安克雷奇头饰草模.blend")


def test_build_blender_command_args(tmp_path: Path):
    blend = tmp_path / "model.blend"
    out = tmp_path / "thumb.png"
    cmd = build_blender_command(
        blender_exe=r"E:\Program Files\Blender Foundation\Blender 5.3\blender.exe",
        blend_path=blend,
        out_path=out,
        width=512,
        height=512,
        opaque=True,
    )
    assert cmd[1] == "-b"
    assert "--factory-startup" in cmd
    assert "--python" in cmd
    assert str(SCRIPT_PATH.resolve()) in cmd
    assert "--" in cmd
    sep = cmd.index("--")
    script_args = cmd[sep + 1 :]
    assert "--out" in script_args
    assert "--width" in script_args
    assert "512" in script_args
    assert "--opaque" in script_args


def test_render_missing_blend_fails_cleanly(tmp_path: Path):
    res = render_blend_thumbnail(tmp_path / "does_not_exist.blend", tmp_path / "out.png")
    assert res.ok is False
    assert res.error and "does not exist" in res.error


def test_render_timeout_handled_cleanly(tmp_path: Path):
    blend = tmp_path / "dummy.blend"
    blend.write_bytes(b"BLENDER-v400")
    fake_exe = tmp_path / "blender.exe"
    fake_exe.write_bytes(b"")

    with mock.patch(
        "model_vault_worker.blender_render.subprocess.run",
        side_effect=subprocess.TimeoutExpired(cmd=["blender"], timeout=5),
    ):
        res = render_blend_thumbnail(
            blend,
            tmp_path / "out.png",
            blender_exe=fake_exe,
            timeout=5.0,
        )
    assert res.ok is False
    assert res.error and "timed out" in res.error.lower()


def test_render_nonzero_exit_reports_stderr(tmp_path: Path):
    blend = tmp_path / "dummy.blend"
    blend.write_bytes(b"BLENDER-v400")
    fake_exe = tmp_path / "blender.exe"
    fake_exe.write_bytes(b"")

    fake_proc = subprocess.CompletedProcess(
        args=["blender"],
        returncode=1,
        stdout="",
        stderr="Error: mock render crash",
    )
    with mock.patch("model_vault_worker.blender_render.subprocess.run", return_value=fake_proc):
        res = render_blend_thumbnail(blend, tmp_path / "out.png", blender_exe=fake_exe)
    assert res.ok is False
    assert res.error and "code 1" in res.error
    assert res.stderr_tail and "mock render crash" in res.stderr_tail


@pytest.mark.skipif(
    not REAL_BLEND_53.is_file() or find_blender_executable() is None,
    reason="Real Blender executable or .blend fixture not present",
)
def test_real_blender_background_studio_render_readonly(tmp_path: Path):
    stat_before = REAL_BLEND_53.stat()
    out_png = tmp_path / "studio_render.png"

    res = render_blend_thumbnail(
        REAL_BLEND_53,
        out_png,
        width=160,
        height=160,
        engine="workbench",
        timeout=60.0,
    )
    stat_after = REAL_BLEND_53.stat()

    # Source .blend MUST remain completely unmodified
    assert stat_before.st_size == stat_after.st_size
    assert stat_before.st_mtime_ns == stat_after.st_mtime_ns

    assert res.ok is True, f"Blender render failed: {res.error} / {res.stderr_tail}"
    assert res.engine == "BLENDER_WORKBENCH"
    assert out_png.is_file()
    if HAS_PILLOW:
        with Image.open(out_png) as im:
            assert im.size == (160, 160)
            rgba = im.convert("RGBA")
            alpha_bytes = rgba.getchannel("A").tobytes()
            opaque_pixels = sum(1 for a in alpha_bytes if a > 0)
            assert opaque_pixels > 200, "Rendered studio thumbnail appears completely blank"
