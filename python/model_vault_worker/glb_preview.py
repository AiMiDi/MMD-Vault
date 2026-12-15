"""Read-only display-only GLB preview exporter wrapper (M6).

Always launches Blender with `--factory-startup --disable-autoexec` and never saves
or mutates the source `.blend` file.
"""

from __future__ import annotations

import json
import os
import subprocess
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence

from .blender_render import _windows_creation_flags, find_blender_executable

GLB_SCRIPT_PATH = Path(__file__).resolve().parent / "blender_glb_script.py"
GLB_MAGIC = b"glTF"


def build_export_glb_command(
    blender_exe: str,
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    objects: Optional[Sequence[str]] = None,
    draco: bool = False,
    apply_modifiers: bool = True,
    script_path: Path = GLB_SCRIPT_PATH,
) -> List[str]:
    cmd = [
        str(blender_exe),
        "-b",
        str(Path(blend_path).resolve()),
        "--factory-startup",
        "--disable-autoexec",
        "--python",
        str(Path(script_path).resolve()),
        "--",
        "--out",
        str(Path(out_path).resolve()),
    ]
    if objects:
        joined = ",".join(str(o).strip() for o in objects if str(o).strip())
        if joined:
            cmd.extend(["--objects", joined])
    if draco:
        cmd.append("--draco")
    if not apply_modifiers:
        cmd.append("--no-apply-modifiers")
    return cmd


def export_blend_to_glb(
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    blender_exe: Optional[str | os.PathLike[str]] = None,
    objects: Optional[Sequence[str]] = None,
    draco: bool = False,
    apply_modifiers: bool = True,
    timeout: float = 120.0,
) -> Dict[str, Any]:
    """Export visible character meshes from a `.blend` file into a display-only `.glb`."""
    src = Path(blend_path)
    dst = Path(out_path)
    if not src.is_file():
        return {"ok": False, "errorCode": "FILE_NOT_FOUND", "error": f"Blend file not found: {src}"}

    try:
        if src.resolve() == dst.resolve():
            return {
                "ok": False,
                "errorCode": "OVERWRITE_FORBIDDEN",
                "error": "Output GLB path must not match source .blend path",
            }
    except OSError:
        pass

    exe = find_blender_executable(blender_exe)
    if not exe:
        return {
            "ok": False,
            "errorCode": "BLENDER_UNAVAILABLE",
            "error": "Blender executable not found (pass --blender-exe or set MODEL_VAULT_BLENDER_PATH)",
        }

    dst.parent.mkdir(parents=True, exist_ok=True)
    cmd = build_export_glb_command(
        exe,
        src,
        dst,
        objects=objects,
        draco=draco,
        apply_modifiers=apply_modifiers,
    )
    t0 = time.monotonic()
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            creationflags=_windows_creation_flags(),
        )
    except subprocess.TimeoutExpired:
        return {
            "ok": False,
            "errorCode": "BLENDER_TIMEOUT",
            "error": f"Blender GLB export timed out after {timeout:.0f}s",
            "elapsedMs": int((time.monotonic() - t0) * 1000),
        }
    except OSError as exc:
        return {
            "ok": False,
            "errorCode": "BLENDER_LAUNCH_FAILED",
            "error": f"Failed to launch Blender: {exc}",
            "elapsedMs": int((time.monotonic() - t0) * 1000),
        }

    elapsed_ms = int((time.monotonic() - t0) * 1000)
    parsed: Optional[Dict[str, Any]] = None
    for line in (proc.stdout or "").splitlines():
        if line.startswith("MV_GLB_RESULT:"):
            try:
                parsed = json.loads(line[len("MV_GLB_RESULT:") :])
            except json.JSONDecodeError:
                pass

    if parsed is not None and not parsed.get("ok"):
        parsed["elapsedMs"] = elapsed_ms
        parsed["blenderExe"] = exe
        return parsed

    if proc.returncode != 0 or parsed is None or not dst.is_file():
        stderr_tail = "\n".join((proc.stderr or "").strip().splitlines()[-10:]) or None
        return {
            "ok": False,
            "errorCode": "BLENDER_GLB_EXPORT_FAILED",
            "error": f"Blender GLB export failed (exit={proc.returncode})",
            "stderrTail": stderr_tail,
            "elapsedMs": elapsed_ms,
        }

    # Verify binary glTF magic header
    try:
        with dst.open("rb") as f:
            magic = f.read(4)
    except OSError as exc:
        return {
            "ok": False,
            "errorCode": "GLB_READ_FAILED",
            "error": f"Exported GLB could not be read: {exc}",
            "elapsedMs": elapsed_ms,
        }

    if magic != GLB_MAGIC:
        return {
            "ok": False,
            "errorCode": "INVALID_GLB_MAGIC",
            "error": f"Exported file does not have valid glTF binary header (got {magic!r})",
            "elapsedMs": elapsed_ms,
        }

    parsed["outputPath"] = str(dst.resolve())
    parsed["fileSize"] = dst.stat().st_size
    parsed["elapsedMs"] = elapsed_ms
    parsed["blenderExe"] = exe
    return parsed
