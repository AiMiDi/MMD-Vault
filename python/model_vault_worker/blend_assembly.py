"""Blender L2 Part Extraction, L3 Outfit Assembly & Pass-2 Re-Open Verification (M7/M8).

Every Blender subprocess runs with `--factory-startup --disable-autoexec` and NEVER
overwrites any source `.blend` file. Both `extract_blend_part` and `assemble_blend`
automatically run an independent second Blender process to re-open the generated `.blend`
read-only and verify objects, materials, UV/vertex groups, drivers, shape keys,
multi-bone pose deformation, image/library links, and optional reference `.blend` parity.
"""

from __future__ import annotations

import json
import os
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence

from .blender_assemble_script import (
    VALID_ARMATURE_MERGE_POLICIES,
    resolve_hook_path,
    validate_hook_name,
)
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
    include_physics_helpers: bool = True,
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
    if not include_physics_helpers:
        cmd.append("--no-physics-helpers")
    return cmd


def build_assemble_blend_command(
    blender_exe: str,
    base_blend: str | os.PathLike[str],
    part_blends: Sequence[str | os.PathLike[str]],
    out_path: str | os.PathLike[str],
    hide_base_objects: Optional[Sequence[str]] = None,
    pack_images: bool = True,
    recipe_json: Optional[str | os.PathLike[str]] = None,
    hooks_dir: Optional[str | os.PathLike[str]] = None,
    armature_merge_policy: Optional[str] = None,
    preserve_physics_helpers: bool = False,
    prune_unused_bones: bool = False,
    prune_orphan_physics_helpers: Optional[bool] = None,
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
    if recipe_json:
        cmd.extend(["--recipe-json", str(Path(recipe_json).resolve())])
    if hooks_dir:
        cmd.extend(["--hooks-dir", str(Path(hooks_dir).resolve())])
    if armature_merge_policy:
        cmd.extend(["--armature-merge-policy", str(armature_merge_policy).strip()])
    if preserve_physics_helpers:
        cmd.append("--preserve-physics-helpers")
    if prune_unused_bones:
        cmd.append("--prune-unused-bones")
    if prune_orphan_physics_helpers is True:
        cmd.append("--prune-orphan-physics")
    elif prune_orphan_physics_helpers is False:
        cmd.append("--no-prune-orphan-physics")
    if not pack_images:
        cmd.append("--no-pack-images")
    return cmd


def build_verify_blend_command(
    blender_exe: str,
    blend_path: str | os.PathLike[str],
    expect_objects: Optional[Sequence[str]] = None,
    pose_check: bool = True,
    pose_bones: Optional[Sequence[str]] = None,
    strict_images: bool = False,
    recipe_json: Optional[str | os.PathLike[str]] = None,
    hooks_dir: Optional[str | os.PathLike[str]] = None,
    reference_blend: Optional[str | os.PathLike[str]] = None,
    max_vertex_delta: Optional[float] = None,
    check_drivers: bool = True,
    check_shape_keys: bool = True,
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
    if pose_bones:
        joined_bones = ",".join(str(b).strip() for b in pose_bones if str(b).strip())
        if joined_bones:
            cmd.extend(["--pose-bones", joined_bones])
    if recipe_json:
        cmd.extend(["--recipe-json", str(Path(recipe_json).resolve())])
    if hooks_dir:
        cmd.extend(["--hooks-dir", str(Path(hooks_dir).resolve())])
    if reference_blend:
        cmd.extend(["--reference-blend", str(Path(reference_blend).resolve())])
    if max_vertex_delta is not None:
        cmd.extend(["--max-vertex-delta", str(float(max_vertex_delta))])
    if not check_drivers:
        cmd.append("--no-check-drivers")
    if not check_shape_keys:
        cmd.append("--no-check-shape-keys")
    if strict_images:
        cmd.append("--strict-images")
    return cmd


def parse_verify_report(raw: Dict[str, Any]) -> Dict[str, Any]:
    """Normalize a raw Blender Pass-2 verify payload into `AssemblyConsistencyReport` shape."""
    summary_raw = raw.get("summary") if isinstance(raw.get("summary"), dict) else {}
    mesh_stats = raw.get("meshStats")
    if not isinstance(mesh_stats, list):
        mesh_stats = raw.get("meshes") if isinstance(raw.get("meshes"), list) else []
    broken_drivers = raw.get("brokenDrivers") if isinstance(raw.get("brokenDrivers"), list) else []
    shape_key_errors = raw.get("shapeKeyErrors") if isinstance(raw.get("shapeKeyErrors"), list) else []
    pose_checks = raw.get("poseChecks") if isinstance(raw.get("poseChecks"), list) else []
    warnings = raw.get("warnings") if isinstance(raw.get("warnings"), list) else []
    errors = raw.get("errors") if isinstance(raw.get("errors"), list) else []
    ref_parity = raw.get("referenceParity") if isinstance(raw.get("referenceParity"), dict) else None

    return {
        "ok": bool(raw.get("ok", False)),
        "passed": bool(raw.get("passed", False)),
        "schemaVersion": int(raw.get("schemaVersion", 1)),
        "engine": str(raw.get("engine", "blender-consistency-v1")),
        "blenderVersion": raw.get("blenderVersion"),
        "blendPath": raw.get("blendPath"),
        "summary": {
            "meshCount": int(summary_raw.get("meshCount", raw.get("verifiedMeshCount", len(mesh_stats)))),
            "armatureCount": int(summary_raw.get("armatureCount", raw.get("armatureCount", 0))),
            "totalVertices": int(summary_raw.get("totalVertices", 0)),
            "totalFaces": int(summary_raw.get("totalFaces", 0)),
            "totalShapeKeys": int(summary_raw.get("totalShapeKeys", 0)),
            "totalBones": int(summary_raw.get("totalBones", 0)),
            "totalUvLayers": int(summary_raw.get("totalUvLayers", 0)),
            "totalVertexGroups": int(summary_raw.get("totalVertexGroups", 0)),
        },
        "meshStats": mesh_stats,
        "driversChecked": int(raw.get("driversChecked", 0)),
        "brokenDrivers": broken_drivers,
        "shapeKeyErrors": shape_key_errors,
        "poseChecks": pose_checks,
        "referenceParity": ref_parity,
        "missingObjects": list(raw.get("missingObjects") or []),
        "missingImages": list(raw.get("missingImages") or []),
        "missingLibraries": list(raw.get("missingLibraries") or []),
        "warnings": warnings,
        "errors": errors,
    }


def _extract_recipe_hooks(recipe_dict: Optional[Dict[str, Any]]) -> Dict[str, str]:
    if not isinstance(recipe_dict, dict):
        return {}
    hooks_raw = recipe_dict.get("hooks")
    if not isinstance(hooks_raw, dict):
        return {}
    out: Dict[str, str] = {}
    for stage in ("preMerge", "postMerge", "postVerify"):
        val = hooks_raw.get(stage)
        if isinstance(val, str) and val.strip():
            out[stage] = val.strip()
    return out


def _write_temp_recipe(recipe_dict: Dict[str, Any]) -> Path:
    fd, tmp_name = tempfile.mkstemp(prefix="mv_recipe_", suffix=".json")
    tmp_path = Path(tmp_name)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        json.dump(recipe_dict, fh, ensure_ascii=False)
    return tmp_path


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
    pose_bones: Optional[Sequence[str]] = None,
    strict_images: bool = False,
    recipe_json: Optional[str | os.PathLike[str]] = None,
    recipe: Optional[Dict[str, Any]] = None,
    hooks_dir: Optional[str | os.PathLike[str]] = None,
    reference_blend: Optional[str | os.PathLike[str]] = None,
    max_vertex_delta: Optional[float] = None,
    check_drivers: bool = True,
    check_shape_keys: bool = True,
    blender_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 90.0,
) -> Dict[str, Any]:
    """Run an independent read-only Blender pass to verify a generated `.blend`."""
    target = Path(blend_path)
    if not target.is_file():
        return {"ok": False, "passed": False, "errorCode": "FILE_NOT_FOUND", "error": f"Blend file not found: {target}"}

    temp_recipe: Optional[Path] = None
    recipe_file: Optional[Path] = None
    recipe_data: Optional[Dict[str, Any]] = recipe
    if recipe_json:
        candidate = Path(recipe_json)
        if not candidate.is_file():
            return {"ok": False, "passed": False, "errorCode": "RECIPE_NOT_FOUND", "error": f"Recipe JSON not found: {candidate}"}
        recipe_file = candidate
        try:
            with open(candidate, "r", encoding="utf-8") as fh:
                recipe_data = json.load(fh)
        except Exception as exc:
            return {"ok": False, "passed": False, "errorCode": "INVALID_RECIPE", "error": f"Invalid recipe JSON: {exc}"}
    elif recipe is not None:
        try:
            temp_recipe = _write_temp_recipe(recipe)
            recipe_file = temp_recipe
        except Exception as exc:
            return {"ok": False, "passed": False, "errorCode": "INVALID_RECIPE", "error": f"Failed to serialize recipe JSON: {exc}"}

    try:
        # Validate any requested postVerify hook strictly before spawning Blender
        hooks = _extract_recipe_hooks(recipe_data)
        if hooks.get("postVerify"):
            try:
                validate_hook_name(hooks["postVerify"])
                resolve_hook_path(hooks["postVerify"], hooks_dir)
            except ValueError as exc:
                return {"ok": False, "passed": False, "errorCode": "INVALID_HOOK", "error": str(exc)}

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
            pose_bones=pose_bones,
            strict_images=strict_images,
            recipe_json=recipe_file,
            hooks_dir=hooks_dir,
            reference_blend=reference_blend,
            max_vertex_delta=max_vertex_delta,
            check_drivers=check_drivers,
            check_shape_keys=check_shape_keys,
        )
        res = _run_blender_json(cmd, timeout=timeout)
        res["blenderExe"] = exe
        return res
    finally:
        if temp_recipe is not None:
            try:
                temp_recipe.unlink(missing_ok=True)
            except OSError:
                pass


def extract_blend_part(
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    objects: Sequence[str],
    include_armature: bool = True,
    pack_images: bool = True,
    include_physics_helpers: bool = True,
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
        include_physics_helpers=include_physics_helpers,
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
    recipe_json: Optional[str | os.PathLike[str]] = None,
    recipe: Optional[Dict[str, Any]] = None,
    hooks_dir: Optional[str | os.PathLike[str]] = None,
    armature_merge_policy: Optional[str] = None,
    preserve_physics_helpers: bool = False,
    prune_unused_bones: bool = False,
    prune_orphan_physics_helpers: Optional[bool] = None,
    blender_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 180.0,
) -> Dict[str, Any]:
    """Assemble base `.blend` + selected part `.blend`s into a new `.blend` at `out_path`,
    then re-open it in an independent second Blender pass to verify geometry, links, drivers,
    shape keys, pose deformation & optional reference parity.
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

    if armature_merge_policy and armature_merge_policy not in VALID_ARMATURE_MERGE_POLICIES:
        return {
            "ok": False,
            "errorCode": "INVALID_MERGE_POLICY",
            "error": f"Invalid armatureMergePolicy: {armature_merge_policy!r}",
        }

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

    temp_recipe: Optional[Path] = None
    recipe_file: Optional[Path] = None
    recipe_data: Optional[Dict[str, Any]] = recipe
    if recipe_json:
        candidate = Path(recipe_json)
        if not candidate.is_file():
            return {"ok": False, "errorCode": "RECIPE_NOT_FOUND", "error": f"Recipe JSON not found: {candidate}"}
        recipe_file = candidate
        try:
            with open(candidate, "r", encoding="utf-8") as fh:
                recipe_data = json.load(fh)
        except Exception as exc:
            return {"ok": False, "errorCode": "INVALID_RECIPE", "error": f"Invalid recipe JSON: {exc}"}
    elif recipe is not None:
        try:
            temp_recipe = _write_temp_recipe(recipe)
            recipe_file = temp_recipe
        except Exception as exc:
            return {"ok": False, "errorCode": "INVALID_RECIPE", "error": f"Failed to serialize recipe JSON: {exc}"}

    try:
        hooks = _extract_recipe_hooks(recipe_data)
        if hooks:
            for stage, h_name in hooks.items():
                try:
                    validate_hook_name(h_name)
                    resolve_hook_path(h_name, hooks_dir)
                except ValueError as exc:
                    return {
                        "ok": False,
                        "errorCode": "INVALID_HOOK",
                        "error": f"Invalid {stage} hook: {exc}",
                    }
            # Hooks always require mandatory Pass-2 verification
            verify = True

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
            recipe_json=recipe_file,
            hooks_dir=hooks_dir,
            armature_merge_policy=armature_merge_policy,
            preserve_physics_helpers=preserve_physics_helpers,
            prune_unused_bones=prune_unused_bones,
            prune_orphan_physics_helpers=prune_orphan_physics_helpers,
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
                recipe_json=recipe_file,
                hooks_dir=hooks_dir,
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
    finally:
        if temp_recipe is not None:
            try:
                temp_recipe.unlink(missing_ok=True)
            except OSError:
                pass
