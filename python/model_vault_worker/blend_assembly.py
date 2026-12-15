"""Blender L2 Part Extraction, L3 Outfit Assembly & Pass-2 Re-Open Verification (M7/M8).

Every Blender subprocess runs with `--factory-startup --disable-autoexec` and NEVER
overwrites any source `.blend` file. Both `extract_blend_part` and `assemble_blend`
automatically run an independent second Blender process to re-open the generated `.blend`
read-only and verify objects, materials, shape keys, image/library links, and pose sanity.
"""

from __future__ import annotations

import json
import os
import subprocess
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence

from .blender_render import _windows_creation_flags, find_blender_executable

ASSEMBLE_SCRIPT_PATH = Path(__file__).resolve().parent / "blender_assemble_script.py"
RESULT_PREFIX = "MV_ASSEMBLY_RESULT:"


def build_extract_part_command(
    blender_exe: str,
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    objects: Sequence[str],
    include_armature: bool = True,
    pack_images: bool = True,
    script_path: Path = ASSEMBLE_SCRIPT_PATH,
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
        "extract",
        "--out",
        str(Path(out_path).resolve()),
        "--objects",
        ",".join(str(o).strip() for o in objects if str(o).strip()),
    ]
    if not include_armature:
        cmd.append("--no-armature")
    if not pack_images:
        cmd.append("--no-pack-images")
    return cmd


def build_assemble_blend_command(
    blender_exe: str,
    base_blend: str | os.PathLike[str],
    part_blends: Sequence[str | os.PathLike[str]],
    out_path: str | os.PathLike[str],
    hide_base_objects: Optional[Sequence[str]] = None,
    pack_images: bool = True,
    script_path: Path = ASSEMBLE_SCRIPT_PATH,
) -> List[str]:
    cmd = [
        str(blender_exe),
        "-b",
        str(Path(base_blend).resolve()),
        "--factory-startup",
        "--disable-autoexec",
        "--python",
        str(Path(script_path).resolve()),
        "--",
        "assemble",
        "--out",
        str(Path(out_path).resolve()),
    ]
    for p in part_blends:
        cmd.extend(["--part", str(Path(p).resolve())])
    if hide_base_objects:
        joined = ",".join(str(o).strip() for o in hide_base_objects if str(o).strip())
        if joined:
            cmd.extend(["--hide-base-objects", joined])
    if not pack_images:
        cmd.append("--no-pack-images")
    return cmd


def build_verify_blend_command(
    blender_exe: str,
    blend_path: str | os.PathLike[str],
    expect_objects: Optional[Sequence[str]] = None,
    pose_check: bool = True,
    strict_images: bool = False,
    script_path: Path = ASSEMBLE_SCRIPT_PATH,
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
        "verify",
    ]
    if expect_objects:
        joined = ",".join(str(o).strip() for o in expect_objects if str(o).strip())
        if joined:
            cmd.extend(["--expect-objects", joined])
    if pose_check:
        cmd.append("--pose-check")
    if strict_images:
        cmd.append("--strict-images")
    return cmd


def _run_blender_json(cmd: Sequence[str], timeout: float) -> Dict[str, Any]:
    t0 = time.monotonic()
    try:
        proc = subprocess.run(
            list(cmd),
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
            "error": f"Blender process timed out after {timeout:.0f}s",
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
        if line.startswith(RESULT_PREFIX):
            try:
                parsed = json.loads(line[len(RESULT_PREFIX) :])
            except json.JSONDecodeError:
                pass

    if parsed is not None:
        parsed["elapsedMs"] = elapsed_ms
        parsed["exitCode"] = proc.returncode
        return parsed

    stderr_tail = "\n".join((proc.stderr or "").strip().splitlines()[-10:]) or None
    return {
        "ok": False,
        "errorCode": "BLENDER_EXECUTION_FAILED",
        "error": f"Blender command failed (exit={proc.returncode})",
        "exitCode": proc.returncode,
        "stderrTail": stderr_tail,
        "elapsedMs": elapsed_ms,
    }


def verify_blend_reopen(
    blend_path: str | os.PathLike[str],
    expect_objects: Optional[Sequence[str]] = None,
    pose_check: bool = True,
    strict_images: bool = False,
    blender_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 90.0,
) -> Dict[str, Any]:
    """Run an independent read-only Blender pass to verify a generated `.blend`."""
    target = Path(blend_path)
    if not target.is_file():
        return {"ok": False, "passed": False, "errorCode": "FILE_NOT_FOUND", "error": f"Blend file not found: {target}"}

    exe = find_blender_executable(blender_exe)
    if not exe:
        return {
            "ok": False,
            "passed": False,
            "errorCode": "BLENDER_UNAVAILABLE",
            "error": "Blender executable not found",
        }

    cmd = build_verify_blend_command(
        exe,
        target,
        expect_objects=expect_objects,
        pose_check=pose_check,
        strict_images=strict_images,
    )
    res = _run_blender_json(cmd, timeout=timeout)
    res["blenderExe"] = exe
    return res


def extract_blend_part(
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    objects: Sequence[str],
    include_armature: bool = True,
    pack_images: bool = True,
    verify: bool = True,
    blender_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 120.0,
) -> Dict[str, Any]:
    """Extract specified mesh object(s) + dependencies into a new standalone `.blend`,
    then re-open it in an independent second Blender pass to verify integrity.
    """
    src = Path(blend_path)
    dst = Path(out_path)
    cleaned_objs = [str(o).strip() for o in objects if str(o).strip()]
    if not cleaned_objs:
        return {"ok": False, "errorCode": "NO_OBJECTS_SPECIFIED", "error": "At least one object name is required"}
    if not src.is_file():
        return {"ok": False, "errorCode": "FILE_NOT_FOUND", "error": f"Blend file not found: {src}"}
    try:
        if src.resolve() == dst.resolve():
            return {
                "ok": False,
                "errorCode": "OVERWRITE_FORBIDDEN",
                "error": "Output .blend path must not overwrite source .blend",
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
    cmd = build_extract_part_command(
        exe,
        src,
        dst,
        objects=cleaned_objs,
        include_armature=include_armature,
        pack_images=pack_images,
    )
    res = _run_blender_json(cmd, timeout=timeout)
    res["blenderExe"] = exe
    if not res.get("ok") or not dst.is_file():
        res["ok"] = False
        return res

    if verify:
        verification = verify_blend_reopen(
            dst,
            expect_objects=res.get("extractedMeshes") or cleaned_objs,
            pose_check=include_armature,
            strict_images=False,
            blender_exe=exe,
            timeout=timeout,
        )
        res["verification"] = verification
        res["verified"] = bool(verification.get("passed"))
        if not res["verified"]:
            res["ok"] = False
            res["errorCode"] = "REOPEN_VERIFICATION_FAILED"
            res["error"] = "; ".join(verification.get("errors") or ["Re-open verification failed"])
    else:
        res["verified"] = False

    return res


def assemble_blend(
    base_blend: str | os.PathLike[str],
    part_blends: Sequence[str | os.PathLike[str]],
    out_path: str | os.PathLike[str],
    hide_base_objects: Optional[Sequence[str]] = None,
    pack_images: bool = True,
    verify: bool = True,
    blender_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 180.0,
) -> Dict[str, Any]:
    """Assemble base `.blend` + selected part `.blend`s into a new `.blend` at `out_path`,
    then re-open it in an independent second Blender pass to verify geometry, links & pose sanity.
    """
    base = Path(base_blend)
    dst = Path(out_path)
    parts = [Path(p) for p in part_blends if str(p).strip()]
    if not base.is_file():
        return {"ok": False, "errorCode": "FILE_NOT_FOUND", "error": f"Base .blend not found: {base}"}
    if not parts:
        return {"ok": False, "errorCode": "NO_PARTS_SPECIFIED", "error": "At least one part .blend is required"}

    for p in parts:
        if not p.is_file():
            return {"ok": False, "errorCode": "PART_NOT_FOUND", "error": f"Part .blend not found: {p}"}

    try:
        dst_res = dst.resolve()
        if dst_res == base.resolve() or any(dst_res == p.resolve() for p in parts):
            return {
                "ok": False,
                "errorCode": "OVERWRITE_FORBIDDEN",
                "error": "Output .blend path must not overwrite the base or any part .blend",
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
    cmd = build_assemble_blend_command(
        exe,
        base,
        parts,
        dst,
        hide_base_objects=hide_base_objects,
        pack_images=pack_images,
    )
    res = _run_blender_json(cmd, timeout=timeout)
    res["blenderExe"] = exe
    if not res.get("ok") or not dst.is_file():
        res["ok"] = False
        return res

    if verify:
        expected_objs = list(res.get("assembledMeshes") or [])
        verification = verify_blend_reopen(
            dst,
            expect_objects=expected_objs,
            pose_check=True,
            strict_images=False,
            blender_exe=exe,
            timeout=timeout,
        )
        res["verification"] = verification
        res["verified"] = bool(verification.get("passed"))
        if not res["verified"]:
            res["ok"] = False
            res["errorCode"] = "REOPEN_VERIFICATION_FAILED"
            res["error"] = "; ".join(verification.get("errors") or ["Re-open verification failed"])
    else:
        res["verified"] = False

    return res
