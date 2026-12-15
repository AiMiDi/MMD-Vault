"""Read-only Blender `.blend` part & dependency indexer wrapper (M4).

Always launches Blender with `--factory-startup --disable-autoexec` and never saves
or mutates the source `.blend` file.
"""

from __future__ import annotations

import json
import os
import subprocess
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

from .blender_render import _windows_creation_flags, find_blender_executable

PART_SCRIPT_PATH = Path(__file__).resolve().parent / "blender_part_script.py"


def build_index_blend_command(
    blender_exe: str,
    blend_path: str | os.PathLike[str],
    script_path: Path = PART_SCRIPT_PATH,
) -> List[str]:
    return [
        str(blender_exe),
        "-b",
        str(Path(blend_path).resolve()),
        "--factory-startup",
        "--disable-autoexec",
        "--python",
        str(Path(script_path).resolve()),
        "--",
    ]


def index_blend_parts(
    blend_path: str | os.PathLike[str],
    blender_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 90.0,
) -> Dict[str, Any]:
    """Run read-only Blender background indexing of collections, meshes, shape keys, and deps."""
    blend_file = Path(blend_path)
    if not blend_file.is_file():
        return {"ok": False, "errorCode": "FILE_NOT_FOUND", "error": f"Blend file not found: {blend_file}"}

    exe = find_blender_executable(blender_exe)
    if not exe:
        return {
            "ok": False,
            "errorCode": "BLENDER_UNAVAILABLE",
            "error": "Blender executable not found (pass --blender-exe or set MODEL_VAULT_BLENDER_PATH)",
        }

    cmd = build_index_blend_command(exe, blend_file)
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
            "error": f"Blender part indexing timed out after {timeout:.0f}s",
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
        if line.startswith("MV_PARTS_RESULT:"):
            try:
                parsed = json.loads(line[len("MV_PARTS_RESULT:") :])
            except json.JSONDecodeError:
                pass

    if proc.returncode != 0 or parsed is None:
        stderr_tail = "\n".join((proc.stderr or "").strip().splitlines()[-10:]) or None
        return {
            "ok": False,
            "errorCode": "BLENDER_INDEX_FAILED",
            "error": f"Blender part indexing failed (exit={proc.returncode})",
            "stderrTail": stderr_tail,
            "elapsedMs": elapsed_ms,
        }

    parsed["elapsedMs"] = elapsed_ms
    parsed["blenderExe"] = exe
    return parsed
