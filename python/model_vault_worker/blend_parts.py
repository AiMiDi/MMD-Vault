"""Read-only Blender `.blend` part & dependency indexer wrapper (M4).

Always launches Blender with `--factory-startup --disable-autoexec` and never saves
or mutates the source `.blend` file.
"""

from __future__ import annotations

import json
import os
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence

from .blender_render import _windows_creation_flags, find_blender_executable

PART_SCRIPT_PATH = Path(__file__).resolve().parent / "blender_part_script.py"


def build_index_blend_command(
    blender_exe: str,
    blend_path: str | os.PathLike[str],
    script_path: Path = PART_SCRIPT_PATH,
    slot_rules_json: Optional[str | os.PathLike[str]] = None,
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
    ]
    if slot_rules_json:
        cmd.extend(["--slot-rules-json", str(Path(slot_rules_json).resolve())])
    return cmd


def index_blend_parts(
    blend_path: str | os.PathLike[str],
    blender_exe: Optional[str | os.PathLike[str]] = None,
    slot_rules_json: Optional[str | os.PathLike[str]] = None,
    slot_rules: Optional[Sequence[Dict[str, Any]]] = None,
    timeout: float = 90.0,
) -> Dict[str, Any]:
    """Run read-only Blender background indexing of collections, meshes, shape keys, and deps."""
    blend_file = Path(blend_path)
    if not blend_file.is_file():
        return {"ok": False, "errorCode": "FILE_NOT_FOUND", "error": f"Blend file not found: {blend_file}"}

    rules_file: Optional[Path] = None
    temp_rules_path: Optional[Path] = None

    if slot_rules_json:
        candidate = Path(slot_rules_json)
        if not candidate.is_file():
            return {
                "ok": False,
                "errorCode": "SLOT_RULES_NOT_FOUND",
                "error": f"Slot rules JSON not found: {candidate}",
            }
        rules_file = candidate
    elif slot_rules is not None:
        fd, tmp_name = tempfile.mkstemp(prefix="mv_slot_rules_", suffix=".json")
        temp_rules_path = Path(tmp_name)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                json.dump(list(slot_rules), fh, ensure_ascii=False)
            rules_file = temp_rules_path
        except Exception as exc:
            try:
                temp_rules_path.unlink(missing_ok=True)
            except OSError:
                pass
            return {
                "ok": False,
                "errorCode": "SLOT_RULES_WRITE_FAILED",
                "error": f"Failed to write temporary slot rules JSON: {exc}",
            }

    exe = find_blender_executable(blender_exe)
    if not exe:
        if temp_rules_path is not None:
            try:
                temp_rules_path.unlink(missing_ok=True)
            except OSError:
                pass
        return {
            "ok": False,
            "errorCode": "BLENDER_UNAVAILABLE",
            "error": "Blender executable not found (pass --blender-exe or set MODEL_VAULT_BLENDER_PATH)",
        }

    cmd = build_index_blend_command(exe, blend_file, slot_rules_json=rules_file)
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
    finally:
        if temp_rules_path is not None:
            try:
                temp_rules_path.unlink(missing_ok=True)
            except OSError:
                pass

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
