"""Blender-embedded L2 Part Extractor, L3 Assembler & Pass-2 Re-Open Verifier (M7/M8).

Executed inside Blender background mode with strict safety flags:
    blender -b <file.blend> --factory-startup --disable-autoexec --python blender_assemble_script.py -- <subcommand> ...

Subcommands:
  - extract: isolate specified object(s) + armature + dependencies into a new standalone `.blend` at `--out`.
  - assemble: combine base `.blend` + one or more `--part` `.blend` files into a new `.blend` at `--out`
              (supports `--recipe-json` AssemblyRecipeV1, incremental bone merge, physics helper preservation,
              and allow-listed `--hooks-dir` hooks).
  - verify: read-only Pass-2 consistency verification of geometry, UV/vertex groups, drivers, shape keys,
            multi-bone pose deformation, images/libs, and optional reference `.blend` parity.

NEVER mutates or overwrites any input `.blend` file. Emits `MV_ASSEMBLY_RESULT:<json>` to stdout.
"""

from __future__ import annotations

import argparse
import ast
import importlib.util
import json
import math
import os
import re
import sys
from collections import deque
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

try:
    import bpy  # type: ignore
    from mathutils import Euler, Vector  # type: ignore
except ImportError:  # pragma: no cover - allows pure-Python unit tests outside Blender
    bpy = None  # type: ignore[assignment]
    Euler = None  # type: ignore[assignment]
    Vector = None  # type: ignore[assignment]

HELPER_NAME_KEYWORDS = (
    "rigidbody",
    "rigidbodies",
    "rigid_body",
    "mmd_rigid",
    "mmd_joint",
    "joint",
    "joints",
    "collider",
    "collision",
    "boneshape",
    "custom_shape",
    "widget",
    "wgt_",
    "cs_",
    "floor",
    "ground",
    "backdrop",
    "studio",
    "shadow_catcher",
    "reference",
    "ref_",
    "_ref",
    "参考",
    "proxy",
    "cage",
    "_rb",
    "_jnt",
)

HELPER_COLLECTION_KEYWORDS = (
    "rigid",
    "joint",
    "physics",
    "widget",
    "wgt",
    "boneshape",
    "collider",
    "collision",
    "reference",
    "参考",
    "camera",
    "light",
    "studio",
)

HELPER_ANCESTOR_KEYWORDS = (
    "rigid",
    "joint",
    "physics",
    "collider",
    "collision",
    "widget",
    "boneshape",
    "custom_shape",
    "reference",
    "参考",
    "proxy",
    "cage",
)

PHYSICS_KEYWORDS = (
    "rigidbody",
    "rigidbodies",
    "rigid_body",
    "mmd_rigid",
    "mmd_joint",
    "joint",
    "joints",
    "physics",
    "collider",
    "collision",
    "_rb",
    "_jnt",
)

# Preferred candidate bones for pose sanity check (MMD JP + English standard names)
POSE_TEST_BONE_CANDIDATES = (
    "上半身",
    "上半身2",
    "腰",
    "首",
    "頭",
    "右腕",
    "左腕",
    "spine",
    "chest",
    "upper_body",
    "upperbody",
    "neck",
    "head",
    "arm.l",
    "arm.r",
    "upper_arm.l",
    "upper_arm.r",
)

HAIR_BONE_KEYWORDS = ("hair", "bang", "ponytail", "braid", "髪", "发", "前髪", "後髪", "后发", "辫")

VALID_ARMATURE_MERGE_POLICIES: Set[str] = {
    "merge_incremental_bones",
    "rebind_only",
    "keep_separate",
}

HOOK_NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}\.py$")
_BONE_DATA_PATH_RE = re.compile(r'(pose\.bones|bones)\[(["\'])([^"\']+)\2\]')

_DRIVER_SOURCE = "_mv_driver_source_v1"

_POSE_BONE_SCALAR_PROPS = (
    "rotation_mode",
    "lock_rotation_w",
    "use_ik_limit_x",
    "use_ik_limit_y",
    "use_ik_limit_z",
    "ik_min_x",
    "ik_max_x",
    "ik_min_y",
    "ik_max_y",
    "ik_min_z",
    "ik_max_z",
    "ik_stiffness_x",
    "ik_stiffness_y",
    "ik_stiffness_z",
    "ik_stretch",
    "use_custom_shape_bone_size",
)

_POSE_BONE_VECTOR_PROPS = (
    "lock_location",
    "lock_rotation",
    "lock_scale",
    "custom_shape_scale_xyz",
    "custom_shape_translation",
    "custom_shape_rotation_euler",
)

_CONSTRAINT_SKIP_PROPS = {
    "rna_type",
    "type",
    "name",
    "target",
    "subtarget",
    "targets",
    "is_valid",
    "is_override_data",
    "error_location",
    "error_rotation",
    "active",
}


# ---------------------------------------------------------------------------
# Pure-Python helpers (directly unit-testable without Blender)
# ---------------------------------------------------------------------------

def validate_hook_name(hook_name: str) -> str:
    """Validate an allow-listed hook filename strictly (no separators, `..`, or non-`.py`)."""
    if not isinstance(hook_name, str):
        raise ValueError("Hook name must be a string")
    if "\x00" in hook_name:
        raise ValueError("Hook name contains null byte")
    if "/" in hook_name or "\\" in hook_name or ":" in hook_name or ".." in hook_name:
        raise ValueError(f"Hook name must be a plain filename without path separators or '..': {hook_name!r}")
    if not HOOK_NAME_RE.match(hook_name):
        raise ValueError(f"Hook name must match {HOOK_NAME_RE.pattern}: {hook_name!r}")
    return hook_name


def resolve_hook_path(hook_name: str, hooks_dir: Optional[str | os.PathLike[str]]) -> Path:
    """Resolve and canonicalize a hook script inside the explicitly allowed `hooks_dir`."""
    safe_name = validate_hook_name(hook_name)
    if not hooks_dir:
        raise ValueError(f"Hook {safe_name!r} requested without an explicit --hooks-dir")
    try:
        canon_dir = Path(hooks_dir).resolve(strict=True)
    except OSError as exc:
        raise ValueError(f"Hooks directory does not exist or cannot be resolved: {hooks_dir!r}") from exc
    if not canon_dir.is_dir():
        raise ValueError(f"Hooks path is not a directory: {canon_dir}")

    candidate = canon_dir / safe_name
    try:
        canon_hook = candidate.resolve(strict=True)
    except OSError as exc:
        raise ValueError(f"Hook script not found: {safe_name!r}") from exc

    if canon_hook.parent != canon_dir:
        raise ValueError(f"Hook path escapes allow-listed hooks directory: {safe_name!r}")
    if not canon_hook.is_file():
        raise ValueError(f"Hook path is not a regular file: {safe_name!r}")
    if canon_hook.suffix.lower() != ".py":
        raise ValueError(f"Hook script must be a .py file: {safe_name!r}")
    return canon_hook


def topological_sort_bones(
    bone_names: Sequence[str],
    parent_map: Dict[str, Optional[str]],
    existing_bones: Set[str],
    bone_remap: Optional[Dict[str, str]] = None,
) -> List[str]:
    """Return missing source bone names sorted in topological parent-first order.

    Cycle-safe and preserves input order among ready bones at each level.
    """
    remap = bone_remap or {}
    missing_src: List[str] = []
    missing_set: Set[str] = set()
    for name in bone_names:
        dst = remap.get(name, name)
        if dst not in existing_bones and name not in missing_set:
            missing_src.append(name)
            missing_set.add(name)

    if not missing_src:
        return []

    children: Dict[str, List[str]] = {n: [] for n in missing_src}
    in_degree: Dict[str, int] = {n: 0 for n in missing_src}
    for name in missing_src:
        parent = parent_map.get(name)
        if parent is not None and parent in missing_set and parent != name:
            children[parent].append(name)
            in_degree[name] += 1

    queue: deque[str] = deque(n for n in missing_src if in_degree[n] == 0)
    ordered: List[str] = []
    emitted: Set[str] = set()

    while queue:
        cur = queue.popleft()
        if cur in emitted:
            continue
        emitted.add(cur)
        ordered.append(cur)
        for ch in children[cur]:
            in_degree[ch] -= 1
            if in_degree[ch] == 0:
                queue.append(ch)

    # Guard against any pathological cycle: append remaining deterministically
    if len(ordered) < len(missing_src):
        for name in missing_src:
            if name not in emitted:
                ordered.append(name)

    return ordered


def _dedupe_str_list(items: Sequence[Any]) -> List[str]:
    out: List[str] = []
    seen: Set[str] = set()
    for item in items:
        s = str(item).strip()
        if s and s not in seen:
            seen.add(s)
            out.append(s)
    return out


def remap_bone_data_path(data_path: str, bone_remap: Dict[str, str]) -> str:
    """Rewrite bone names inside `pose.bones["..."]` / `bones["..."]` data paths."""
    if not data_path or not bone_remap:
        return data_path

    def _repl(match: re.Match[str]) -> str:
        prefix, quote, bone_name = match.group(1), match.group(2), match.group(3)
        mapped = bone_remap.get(bone_name, bone_name)
        return f"{prefix}[{quote}{mapped}{quote}]"

    return _BONE_DATA_PATH_RE.sub(_repl, data_path)


def load_recipe_config(
    recipe_path: Optional[str],
    cli_hide_base_objects: Optional[str] = None,
    cli_armature_merge_policy: Optional[str] = None,
    cli_preserve_physics_helpers: bool = False,
) -> Dict[str, Any]:
    """Load and normalize an `AssemblyRecipeV1` JSON document merged with CLI flags."""
    raw: Dict[str, Any] = {}
    if recipe_path:
        with open(recipe_path, "r", encoding="utf-8") as fh:
            loaded = json.load(fh)
        if not isinstance(loaded, dict):
            raise ValueError("Recipe JSON must be an object")
        raw = loaded

    blender_cfg = raw.get("blender") if isinstance(raw.get("blender"), dict) else {}
    slots_cfg = raw.get("slots") if isinstance(raw.get("slots"), dict) else {}
    hooks_raw = raw.get("hooks") if isinstance(raw.get("hooks"), dict) else {}
    verify_raw = blender_cfg.get("verify") if isinstance(blender_cfg.get("verify"), dict) else {}

    policy = (
        cli_armature_merge_policy
        or blender_cfg.get("armatureMergePolicy")
        or "merge_incremental_bones"
    )
    policy = str(policy).strip()
    if policy not in VALID_ARMATURE_MERGE_POLICIES:
        raise ValueError(
            f"Invalid armatureMergePolicy {policy!r}; expected one of {sorted(VALID_ARMATURE_MERGE_POLICIES)}"
        )

    hide_list: List[Any] = []
    if isinstance(blender_cfg.get("hideBaseObjects"), list):
        hide_list.extend(blender_cfg["hideBaseObjects"])

    bone_remap: Dict[str, str] = {}
    raw_remap = blender_cfg.get("boneRemapMap")
    if isinstance(raw_remap, dict):
        for k, v in raw_remap.items():
            sk, sv = str(k).strip(), str(v).strip()
            if sk and sv:
                bone_remap[sk] = sv

    slot_overrides: Dict[str, Dict[str, Any]] = {}
    for slot_key, s_val in slots_cfg.items():
        if not isinstance(s_val, dict):
            continue
        s_hide = _dedupe_str_list(s_val.get("hideBaseObjects") or [])
        hide_list.extend(s_hide)
        s_remap_raw = s_val.get("boneRemapMap")
        s_remap: Dict[str, str] = {}
        if isinstance(s_remap_raw, dict):
            for k, v in s_remap_raw.items():
                sk, sv = str(k).strip(), str(v).strip()
                if sk and sv:
                    s_remap[sk] = sv
                    bone_remap[sk] = sv
        s_policy = s_val.get("armatureMergePolicy")
        if s_policy is not None:
            s_policy = str(s_policy).strip()
            if s_policy not in VALID_ARMATURE_MERGE_POLICIES:
                raise ValueError(f"Invalid slot armatureMergePolicy {s_policy!r} for slot {slot_key!r}")
        slot_overrides[str(slot_key)] = {
            "hideBaseObjects": s_hide,
            "stripBaseMaterials": _dedupe_str_list(s_val.get("stripBaseMaterials") or []),
            "armatureMergePolicy": s_policy,
            "boneRemapMap": s_remap,
            "allowTextureRewrite": s_val.get("allowTextureRewrite"),
            "overlayPaths": _dedupe_str_list(s_val.get("overlayPaths") or []),
        }

    if cli_hide_base_objects:
        hide_list.extend(s.strip() for s in cli_hide_base_objects.split(",") if s.strip())

    hooks: Dict[str, Optional[str]] = {}
    for stage in ("preMerge", "postMerge", "postVerify"):
        val = hooks_raw.get(stage)
        if val is None or (isinstance(val, str) and not val.strip()):
            hooks[stage] = None
        else:
            hooks[stage] = validate_hook_name(str(val).strip())

    max_delta_raw = verify_raw.get("maxVertexDelta")
    max_delta: Optional[float] = None
    if max_delta_raw is not None:
        max_delta = float(max_delta_raw)
        if not math.isfinite(max_delta) or max_delta < 0.0:
            raise ValueError(f"Invalid verify.maxVertexDelta: {max_delta_raw!r}")

    ref_blend = verify_raw.get("referenceBlendPath")
    ref_blend_str = str(ref_blend).strip() if isinstance(ref_blend, str) and ref_blend.strip() else None

    return {
        "schemaVersion": int(raw.get("schemaVersion") or 1),
        "mode": str(raw.get("mode") or "free_compose"),
        "baseSlot": str(raw.get("baseSlot") or "body"),
        "strictExactRestore": bool(raw.get("strictExactRestore", False)),
        "armatureMergePolicy": policy,
        "hideBaseObjects": _dedupe_str_list(hide_list),
        "boneRemapMap": bone_remap,
        "preservePhysicsHelpers": bool(cli_preserve_physics_helpers or blender_cfg.get("preservePhysicsHelpers", False)),
        "slots": slot_overrides,
        "hooks": hooks,
        "verify": {
            "checkDrivers": bool(verify_raw.get("checkDrivers", True)),
            "checkShapeKeys": bool(verify_raw.get("checkShapeKeys", True)),
            "poseTestBones": _dedupe_str_list(verify_raw.get("poseTestBones") or []),
            "referenceBlendPath": ref_blend_str,
            "maxVertexDelta": max_delta,
        },
        "raw": raw,
    }


def _check_driver_expression_syntax(expression: str) -> Optional[str]:
    """Safely check driver expression syntax without executing arbitrary code."""
    expr = (expression or "").strip()
    if not expr:
        return "empty_expression"
    try:
        ast.parse(expr, mode="eval")
    except SyntaxError as exc:
        return f"syntax_error:{exc.msg}"
    return None


# ---------------------------------------------------------------------------
# Blender helpers
# ---------------------------------------------------------------------------

def _mmd_type_of(obj: "bpy.types.Object") -> Optional[str]:
    val = getattr(obj, "mmd_type", None)
    if val:
        return str(val)
    try:
        raw = obj.get("mmd_type")
        if raw:
            return str(raw)
    except Exception:
        pass
    return None


def _build_collection_map(scene: "bpy.types.Scene") -> Dict[str, List[str]]:
    obj_cols: Dict[str, List[str]] = {}

    def walk(col: "bpy.types.Collection", prefix: str) -> None:
        path = f"{prefix}/{col.name}" if prefix else col.name
        for obj in col.objects:
            obj_cols.setdefault(obj.name, []).append(path)
        for child in col.children:
            walk(child, path)

    walk(scene.collection, "")
    return obj_cols


def _is_physics_helper(obj: "bpy.types.Object", col_paths: Sequence[str] = ()) -> bool:
    if getattr(obj, "rigid_body", None) is not None:
        return True
    if getattr(obj, "rigid_body_constraint", None) is not None:
        return True
    mmd_type = _mmd_type_of(obj)
    if mmd_type in ("RIGID_BODY", "JOINT"):
        return True

    anc = obj.parent
    seen: Set[str] = set()
    while anc is not None and anc.name not in seen:
        seen.add(anc.name)
        if _mmd_type_of(anc) in ("RIGID_BODY", "JOINT"):
            return True
        anc_l = anc.name.lower()
        if any(kw in anc_l for kw in ("rigid", "joint", "physics")):
            return True
        anc = anc.parent

    name_l = obj.name.lower()
    if any(kw in name_l for kw in PHYSICS_KEYWORDS):
        return True
    if re.search(r"(^|[._-])(rb|jnt)([._-]|$)", name_l):
        return True
    for cp in col_paths:
        cp_l = cp.lower()
        if any(kw in cp_l for kw in ("rigid", "joint", "physics")):
            return True
    return False


def _is_helper_mesh(obj: "bpy.types.Object", col_paths: Sequence[str] = ()) -> bool:
    if obj.type != "MESH":
        return True
    if getattr(obj, "rigid_body", None) is not None:
        return True
    if getattr(obj, "rigid_body_constraint", None) is not None:
        return True
    if _mmd_type_of(obj) in ("RIGID_BODY", "JOINT", "ROOT", "TRACK_TARGET"):
        return True

    anc = obj.parent
    seen: Set[str] = set()
    while anc is not None and anc.name not in seen:
        seen.add(anc.name)
        if _mmd_type_of(anc) in ("RIGID_BODY", "JOINT"):
            return True
        anc_l = anc.name.lower()
        if any(kw in anc_l for kw in HELPER_ANCESTOR_KEYWORDS):
            return True
        anc = anc.parent

    name_l = obj.name.lower()
    if any(kw in name_l for kw in HELPER_NAME_KEYWORDS):
        return True
    if re.search(r"(^|[._-])(rb|j|jnt|col|wgt|cs)([._-]|$)", name_l):
        return True

    for cp in col_paths:
        cp_l = cp.lower()
        if any(kw in cp_l for kw in HELPER_COLLECTION_KEYWORDS):
            return True

    mesh = obj.data
    if mesh is None or len(mesh.vertices) == 0 or len(mesh.polygons) == 0:
        return True
    return False


def _find_armature_obj(obj: "bpy.types.Object") -> Optional["bpy.types.Object"]:
    for mod in obj.modifiers:
        if mod.type == "ARMATURE" and getattr(mod, "object", None) is not None:
            return mod.object
    if obj.parent is not None and obj.parent.type == "ARMATURE":
        return obj.parent
    return None


def _collect_object_dependencies(
    roots: Sequence["bpy.types.Object"], include_armature: bool
) -> Set["bpy.types.Object"]:
    keep: Set["bpy.types.Object"] = set(roots)
    queue: List["bpy.types.Object"] = list(roots)

    while queue:
        obj = queue.pop()
        for mod in obj.modifiers:
            target = getattr(mod, "object", None)
            if target is not None and target not in keep:
                if mod.type == "ARMATURE" and not include_armature:
                    continue
                keep.add(target)
                queue.append(target)
        for con in obj.constraints:
            target = getattr(con, "target", None)
            if target is not None and target not in keep:
                if target.type == "ARMATURE" and not include_armature:
                    continue
                keep.add(target)
                queue.append(target)
        if obj.parent is not None and obj.parent.type == "ARMATURE" and include_armature:
            if obj.parent not in keep:
                keep.add(obj.parent)
                queue.append(obj.parent)

        # Driver target objects
        anim_sources = [obj.animation_data]
        if obj.data is not None:
            anim_sources.append(getattr(obj.data, "animation_data", None))
            sk = getattr(obj.data, "shape_keys", None)
            if sk is not None:
                anim_sources.append(getattr(sk, "animation_data", None))
        for anim in anim_sources:
            if anim is None or not getattr(anim, "drivers", None):
                continue
            for fc in anim.drivers:
                for var in getattr(fc.driver, "variables", []):
                    for tgt in getattr(var, "targets", []):
                        tid = getattr(tgt, "id", None)
                        if isinstance(tid, bpy.types.Object) and tid not in keep:
                            if tid.type == "ARMATURE" and not include_armature:
                                continue
                            keep.add(tid)
                            queue.append(tid)
    return keep


def _collect_material_images(objects: Sequence["bpy.types.Object"]) -> Set["bpy.types.Image"]:
    imgs: Set["bpy.types.Image"] = set()
    for obj in objects:
        if obj.type != "MESH":
            continue
        for slot in obj.material_slots:
            mat = slot.material
            if mat is None or not getattr(mat, "use_nodes", False) or mat.node_tree is None:
                continue
            for node in mat.node_tree.nodes:
                if node.type == "TEX_IMAGE" and getattr(node, "image", None) is not None:
                    imgs.add(node.image)
                elif node.type == "GROUP" and getattr(node, "node_tree", None) is not None:
                    for sub in node.node_tree.nodes:
                        if sub.type == "TEX_IMAGE" and getattr(sub, "image", None) is not None:
                            imgs.add(sub.image)
    return imgs


def _pack_or_absolutize_images(
    images: Sequence["bpy.types.Image"], pack_images: bool
) -> Tuple[int, List[str]]:
    packed_count = 0
    missing_images: List[str] = []
    for img in images:
        if img.name in ("Render Result", "Viewer Node"):
            continue
        if img.packed_file is not None:
            continue
        if not img.filepath:
            continue
        abs_path = bpy.path.abspath(img.filepath)
        if not abs_path or not os.path.isfile(abs_path):
            missing_images.append(img.filepath or img.name)
            continue
        if pack_images:
            try:
                img.filepath = abs_path
                img.pack()
                packed_count += 1
            except Exception:
                img.filepath = abs_path
        else:
            img.filepath = abs_path
    return packed_count, sorted(set(missing_images))


def _purge_orphans() -> None:
    for _ in range(3):
        try:
            bpy.data.orphans_purge(do_local_ids=True, do_linked_ids=True, do_recursive=True)
        except TypeError:
            try:
                bpy.data.orphans_purge()
            except Exception:
                break
        except Exception:
            break


def _cleanup_empty_collections(root_col: "bpy.types.Collection") -> None:
    for child in list(root_col.children):
        _cleanup_empty_collections(child)
        if len(child.objects) == 0 and len(child.children) == 0:
            try:
                root_col.children.unlink(child)
            except Exception:
                pass
            if child.users == 0:
                try:
                    bpy.data.collections.remove(child)
                except Exception:
                    pass


def _mesh_driver_inputs(objects):
    """Object-valued driver inputs, including those on shape keys."""
    for obj in objects:
        for owner in (obj, obj.data, getattr(obj.data, "shape_keys", None)):
            anim = getattr(owner, "animation_data", None)
            for fc in getattr(anim, "drivers", ()):
                for var in fc.driver.variables:
                    for target in var.targets:
                        source = target.id
                        if isinstance(source, bpy.types.Object) and source.type == "MESH":
                            yield source, target.data_path


def _key_inputs(obj):
    for owner in (obj, obj.data, getattr(obj.data, "shape_keys", None)):
        anim = getattr(owner, "animation_data", None)
        for curve in getattr(anim, "drivers", ()):
            for var in curve.driver.variables:
                for target in var.targets:
                    if target.id_type == "KEY":
                        yield target


def _remember_key_sources(keep):
    """A Key datablock loses its mesh owner when a controller is excluded."""
    sources = {}
    for obj in bpy.data.objects:
        if obj.type == "MESH" and obj.data.shape_keys:
            sources.setdefault(obj.data.shape_keys, []).append(obj)
    for obj in keep:
        if obj.type != "MESH":
            continue
        names = []
        for target in _key_inputs(obj):
            owners = sources.get(target.id, [])
            if owners and not any(o in keep for o in owners):
                if len(owners) != 1:
                    raise ValueError(f"Ambiguous external shape key owner for {obj.name}")
                entry = {"owner": owners[0].name, "path": target.data_path}
                for key in target.id.key_blocks:
                    if key.path_from_id("value") == target.data_path:
                        entry["slider"] = [key.name, key.value, key.slider_min, key.slider_max]
                        break
                names.append(entry)
            else:
                names.append("")
        if any(names):
            obj["_mv_key_sources_v1"] = json.dumps(names)


def _restore_key_sources(obj, base_by_name, warnings):
    raw = obj.get("_mv_key_sources_v1")
    if not raw:
        return
    names = json.loads(raw)
    targets = list(_key_inputs(obj))
    if not isinstance(names, list) or len(names) != len(targets):
        raise ValueError(f"Shape key driver layout changed on {obj.name}")
    for entry, target in zip(names, targets):
        if not entry:
            continue
        name = entry["owner"] if isinstance(entry, dict) else entry
        if isinstance(entry, dict) and entry["path"] != target.data_path:
            raise ValueError(f"Shape key driver path changed on {obj.name}")
        base = base_by_name.get(name)
        keys = base.data.shape_keys if base else None
        if not keys:
            raise ValueError(f"Missing base shape keys on {name!r}")
        try:
            keys.path_resolve(target.data_path)
        except ValueError:
            if not isinstance(entry, dict) or "slider" not in entry:
                raise
            label, value, low, high = entry["slider"]
            prop = "MV: " + label
            if prop not in base:
                base[prop] = float(value)
                base.id_properties_ui(prop).update(min=low, max=high)
                warnings.append(f"Restored missing part control on {name} as {prop}")
            target.id_type = "OBJECT"
            target.id = base
            target.data_path = '["' + bpy.utils.escape_identifier(prop) + '"]'
            continue
        target.id = keys
    del obj["_mv_key_sources_v1"]


# ---------------------------------------------------------------------------
# Safe allow-listed hook runner
# ---------------------------------------------------------------------------

def _run_hook(
    stage: str,
    hook_name: str,
    hooks_dir: Optional[str],
    ctx: Dict[str, Any],
    warnings: List[str],
) -> Dict[str, Any]:
    hook_path = resolve_hook_path(hook_name, hooks_dir)
    mod_name = f"_mv_hook_{stage}_{hook_path.stem}"
    spec = importlib.util.spec_from_file_location(mod_name, str(hook_path))
    if spec is None or spec.loader is None:
        raise ValueError(f"Failed to load hook spec for {hook_name!r}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    entry = getattr(module, "run", None)
    if not callable(entry):
        raise ValueError(f"Hook {hook_name!r} must define a callable run(ctx)")
    res = entry(ctx)
    info: Dict[str, Any] = {
        "stage": stage,
        "hook": hook_name,
        "ok": True,
    }
    if isinstance(res, dict):
        info["result"] = res
        for w in res.get("warnings") or []:
            warnings.append(f"[hook:{stage}:{hook_name}] {w}")
        if res.get("ok") is False:
            info["ok"] = False
            info["error"] = str(res.get("error") or "Hook returned ok=False")
    return info


# ---------------------------------------------------------------------------
# Incremental armature bone merge helpers
# ---------------------------------------------------------------------------

def _get_or_create_collection(name: str, hidden: bool = False) -> "bpy.types.Collection":
    col = bpy.data.collections.get(name)
    if col is None:
        col = bpy.data.collections.new(name)
        bpy.context.scene.collection.children.link(col)
    if hidden:
        try:
            col.hide_viewport = True
            col.hide_render = True
        except Exception:
            pass
    return col


def _enter_object_mode() -> None:
    try:
        if bpy.context.active_object is not None and bpy.context.active_object.mode != "OBJECT":
            bpy.ops.object.mode_set(mode="OBJECT")
    except Exception:
        pass


def _activate_for_mode(obj: "bpy.types.Object") -> Tuple[bool, bool]:
    """Ensure `obj` is linked & visible in active view layer and set as active."""
    scene = bpy.context.scene
    if obj.name not in scene.objects:
        scene.collection.objects.link(obj)
    prev_hv = bool(obj.hide_viewport)
    prev_hs = bool(obj.hide_select)
    obj.hide_viewport = False
    obj.hide_select = False
    try:
        obj.hide_set(False)
    except Exception:
        pass
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    return prev_hv, prev_hs


def _restore_visibility(obj: "bpy.types.Object", prev_state: Tuple[bool, bool]) -> None:
    prev_hv, prev_hs = prev_state
    try:
        obj.hide_viewport = prev_hv
        obj.hide_select = prev_hs
    except Exception:
        pass


def _remap_vertex_groups(obj: "bpy.types.Object", bone_remap: Dict[str, str]) -> int:
    """Rename/merge vertex groups on `obj` according to `bone_remap`. Returns count remapped."""
    if not bone_remap or obj.type != "MESH" or not obj.vertex_groups:
        return 0
    remapped = 0
    for src_name, dst_name in bone_remap.items():
        if not src_name or not dst_name or src_name == dst_name:
            continue
        src_vg = obj.vertex_groups.get(src_name)
        if src_vg is None:
            continue
        dst_vg = obj.vertex_groups.get(dst_name)
        if dst_vg is None:
            src_vg.name = dst_name
        else:
            # Merge weights from src_vg into dst_vg, then delete src_vg
            src_idx = src_vg.index
            dst_idx = dst_vg.index
            mesh = obj.data
            if mesh is not None:
                for v in mesh.vertices:
                    sw = None
                    dw = 0.0
                    for g in v.groups:
                        if g.group == src_idx:
                            sw = g.weight
                        elif g.group == dst_idx:
                            dw = g.weight
                    if sw is not None:
                        dst_vg.add([v.index], min(1.0, dw + sw), "REPLACE")
            obj.vertex_groups.remove(src_vg)
        remapped += 1
    return remapped


def _snapshot_constraint(
    con: "bpy.types.Constraint",
    app_arm: "bpy.types.Object",
    base_armature: "bpy.types.Object",
    bone_remap: Dict[str, str],
) -> Dict[str, Any]:
    data: Dict[str, Any] = {
        "type": con.type,
        "name": con.name,
        "props": {},
    }
    if hasattr(con, "target"):
        tgt = con.target
        if tgt == app_arm:
            data["target"] = base_armature
        else:
            data["target"] = tgt
    if hasattr(con, "subtarget"):
        sub = con.subtarget
        if sub and data.get("target") in (app_arm, base_armature):
            data["subtarget"] = bone_remap.get(sub, sub)
        else:
            data["subtarget"] = sub

    for prop in con.bl_rna.properties:
        pid = prop.identifier
        if pid in _CONSTRAINT_SKIP_PROPS or prop.is_readonly:
            continue
        if prop.type in ("BOOLEAN", "INT", "FLOAT", "STRING", "ENUM"):
            try:
                val = getattr(con, pid)
                if prop.type == "FLOAT" and getattr(prop, "array_length", 0) > 0:
                    data["props"][pid] = tuple(val)
                elif prop.type in ("INT", "BOOLEAN") and getattr(prop, "array_length", 0) > 0:
                    data["props"][pid] = tuple(val)
                else:
                    data["props"][pid] = val
            except Exception:
                pass
    return data


def _snapshot_driver_fcurve(
    fc: Any,
    owner_kind: str,
    app_arm: "bpy.types.Object",
    base_armature: "bpy.types.Object",
    bone_remap: Dict[str, str],
) -> Dict[str, Any]:
    drv = fc.driver
    vars_snap: List[Dict[str, Any]] = []
    for var in getattr(drv, "variables", ()):
        targets_snap: List[Dict[str, Any]] = []
        for t in getattr(var, "targets", ()):
            tid = t.id
            if tid == app_arm:
                new_id = base_armature
                new_bone = bone_remap.get(t.bone_target, t.bone_target) if t.bone_target else t.bone_target
                new_dp = remap_bone_data_path(t.data_path, bone_remap)
            elif tid == app_arm.data:
                new_id = base_armature.data
                new_bone = t.bone_target
                new_dp = remap_bone_data_path(t.data_path, bone_remap)
            else:
                new_id = tid
                new_bone = t.bone_target
                new_dp = t.data_path
            targets_snap.append(
                {
                    "id_type": t.id_type,
                    "id": new_id,
                    "data_path": new_dp,
                    "bone_target": new_bone,
                    "transform_type": getattr(t, "transform_type", None),
                    "transform_space": getattr(t, "transform_space", None),
                    "rotation_mode": getattr(t, "rotation_mode", None),
                    "context_property": getattr(t, "context_property", None),
                }
            )
        vars_snap.append(
            {
                "name": var.name,
                "type": var.type,
                "targets": targets_snap,
            }
        )
    return {
        "owner_kind": owner_kind,
        "data_path": remap_bone_data_path(fc.data_path, bone_remap),
        "array_index": int(fc.array_index),
        "type": drv.type,
        "expression": getattr(drv, "expression", ""),
        "use_self": bool(getattr(drv, "use_self", False)),
        "variables": vars_snap,
    }


def _retarget_drivers_on_objects(
    objects: Sequence["bpy.types.Object"],
    app_arm: "bpy.types.Object",
    base_armature: "bpy.types.Object",
    bone_remap: Dict[str, str],
) -> int:
    retargeted = 0
    seen_anims: Set[int] = set()
    for obj in objects:
        if obj is None:
            continue
        owners = [obj]
        if obj.data is not None:
            owners.append(obj.data)
            sk = getattr(obj.data, "shape_keys", None)
            if sk is not None:
                owners.append(sk)
        for owner in owners:
            anim = getattr(owner, "animation_data", None)
            if anim is None or not getattr(anim, "drivers", None):
                continue
            anim_id = id(anim)
            if anim_id in seen_anims:
                continue
            seen_anims.add(anim_id)
            for fc in anim.drivers:
                for var in getattr(fc.driver, "variables", ()):
                    for t in getattr(var, "targets", ()):
                        changed = False
                        if t.id == app_arm:
                            t.id = base_armature
                            changed = True
                            if t.bone_target:
                                new_b = bone_remap.get(t.bone_target, t.bone_target)
                                if new_b != t.bone_target:
                                    t.bone_target = new_b
                            if t.data_path:
                                new_dp = remap_bone_data_path(t.data_path, bone_remap)
                                if new_dp != t.data_path:
                                    t.data_path = new_dp
                        elif t.id == app_arm.data:
                            t.id = base_armature.data
                            changed = True
                            if t.data_path:
                                new_dp = remap_bone_data_path(t.data_path, bone_remap)
                                if new_dp != t.data_path:
                                    t.data_path = new_dp
                        elif t.id == base_armature and bone_remap:
                            if t.bone_target and t.bone_target in bone_remap:
                                new_b = bone_remap[t.bone_target]
                                if new_b != t.bone_target:
                                    t.bone_target = new_b
                                    changed = True
                            if t.data_path:
                                new_dp = remap_bone_data_path(t.data_path, bone_remap)
                                if new_dp != t.data_path:
                                    t.data_path = new_dp
                                    changed = True
                        if changed:
                            retargeted += 1
    return retargeted


def _merge_armature_bones(
    base_armature: "bpy.types.Object",
    app_arm: "bpy.types.Object",
    base_bones: Set[str],
    bone_remap: Dict[str, str],
    kept_part_meshes: Sequence["bpy.types.Object"],
    physics_helpers: Sequence["bpy.types.Object"],
    keep_shape_objects: Set["bpy.types.Object"],
    warnings: List[str],
) -> Tuple[List[str], int, int]:
    """Incrementally copy missing bones, pose props, constraints, collections & drivers from `app_arm` into `base_armature`.

    Returns `(merged_bone_names, merged_constraint_count, retargeted_driver_count)`.
    """
    if app_arm == base_armature or app_arm.data is None or base_armature.data is None:
        return [], 0, 0

    src_bone_names = [b.name for b in app_arm.data.bones]
    parent_map = {
        b.name: (b.parent.name if b.parent is not None else None)
        for b in app_arm.data.bones
    }
    missing_src = topological_sort_bones(src_bone_names, parent_map, base_bones, bone_remap)
    missing_src_set = set(missing_src)
    merged_dst_names: List[str] = []

    if missing_src:
        # Snapshot transform mapping app_arm local space -> base_armature local space
        arm_xform = base_armature.matrix_world.inverted() @ app_arm.matrix_world
        rot_xform = arm_xform.to_3x3()

        # 1) Snapshot EditBone geometry & flags from app_arm
        _enter_object_mode()
        prev_app_vis = _activate_for_mode(app_arm)
        bone_snaps: List[Dict[str, Any]] = []
        try:
            bpy.ops.object.mode_set(mode="EDIT")
            src_ebs = app_arm.data.edit_bones
            for src_name in missing_src:
                eb = src_ebs.get(src_name)
                if eb is None:
                    continue
                dst_name = bone_remap.get(src_name, src_name)
                head = arm_xform @ eb.head.copy()
                tail = arm_xform @ eb.tail.copy()
                if (tail - head).length < 1e-6:
                    tail = head + Vector((0.0, 0.01, 0.0))
                z_axis = rot_xform @ eb.z_axis.copy()
                parent_dst = None
                if eb.parent is not None:
                    parent_dst = bone_remap.get(eb.parent.name, eb.parent.name)
                bone_snaps.append(
                    {
                        "src_name": src_name,
                        "dst_name": dst_name,
                        "head": head,
                        "tail": tail,
                        "z_axis": z_axis,
                        "roll": float(eb.roll),
                        "parent_dst": parent_dst,
                        "use_connect": bool(eb.use_connect),
                        "use_deform": bool(eb.use_deform),
                        "use_inherit_rotation": bool(eb.use_inherit_rotation),
                        "inherit_scale": str(eb.inherit_scale),
                        "use_local_location": bool(eb.use_local_location),
                        "use_relative_parent": bool(eb.use_relative_parent),
                        "envelope_distance": float(eb.envelope_distance),
                        "envelope_weight": float(eb.envelope_weight),
                        "head_radius": float(eb.head_radius),
                        "tail_radius": float(eb.tail_radius),
                        "bbone_segments": int(eb.bbone_segments),
                    }
                )
        finally:
            _enter_object_mode()
            _restore_visibility(app_arm, prev_app_vis)

        # 2) Snapshot bone collections (Blender 4.x/5.x safe) or layers (3.x fallback)
        has_bone_collections = hasattr(app_arm.data, "collections") and hasattr(base_armature.data, "collections")
        col_snaps: Dict[str, List[str]] = {}
        layer_snaps: Dict[str, List[bool]] = {}
        for snap in bone_snaps:
            b = app_arm.data.bones.get(snap["src_name"])
            if b is None:
                continue
            if has_bone_collections and hasattr(b, "collections"):
                col_snaps[snap["dst_name"]] = [c.name for c in b.collections]
            elif hasattr(b, "layers"):
                layer_snaps[snap["dst_name"]] = list(b.layers)

        # 3) Snapshot PoseBone properties, custom shapes & constraints
        pose_snaps: Dict[str, Dict[str, Any]] = {}
        if app_arm.pose is not None:
            for snap in bone_snaps:
                pb = app_arm.pose.bones.get(snap["src_name"])
                if pb is None:
                    continue
                p_info: Dict[str, Any] = {"scalars": {}, "vectors": {}, "constraints": []}
                for attr in _POSE_BONE_SCALAR_PROPS:
                    if hasattr(pb, attr):
                        try:
                            p_info["scalars"][attr] = getattr(pb, attr)
                        except Exception:
                            pass
                for attr in _POSE_BONE_VECTOR_PROPS:
                    if hasattr(pb, attr):
                        try:
                            p_info["vectors"][attr] = tuple(getattr(pb, attr))
                        except Exception:
                            pass
                cs_obj = getattr(pb, "custom_shape", None)
                if cs_obj is not None:
                    keep_shape_objects.add(cs_obj)
                    p_info["custom_shape"] = cs_obj
                cs_xf = getattr(pb, "custom_shape_transform", None)
                if cs_xf is not None:
                    p_info["custom_shape_transform_name"] = bone_remap.get(cs_xf.name, cs_xf.name)
                for con in pb.constraints:
                    p_info["constraints"].append(
                        _snapshot_constraint(con, app_arm, base_armature, bone_remap)
                    )
                pose_snaps[snap["dst_name"]] = p_info

        # 4) Snapshot drivers on app_arm referencing any merged bone
        driver_snaps: List[Dict[str, Any]] = []
        for owner_kind, anim in (
            ("object", app_arm.animation_data),
            ("data", app_arm.data.animation_data),
        ):
            if anim is None or not getattr(anim, "drivers", None):
                continue
            for fc in anim.drivers:
                dp = fc.data_path or ""
                if any(
                    f'["{sn}"]' in dp or f"['{sn}']" in dp
                    for sn in missing_src_set
                ):
                    driver_snaps.append(
                        _snapshot_driver_fcurve(fc, owner_kind, app_arm, base_armature, bone_remap)
                    )

        # 5) Create EditBones in base_armature (Pass A: geometry/flags, Pass B: parent/connect)
        prev_base_vis = _activate_for_mode(base_armature)
        try:
            bpy.ops.object.mode_set(mode="EDIT")
            dst_ebs = base_armature.data.edit_bones
            created_ebs: Dict[str, Any] = {}
            for snap in bone_snaps:
                dst_name = snap["dst_name"]
                if dst_name in dst_ebs:
                    continue
                eb = dst_ebs.new(dst_name)
                eb.head = snap["head"]
                eb.tail = snap["tail"]
                z_axis = snap["z_axis"]
                if z_axis.length > 1e-6:
                    try:
                        eb.align_roll(z_axis)
                    except Exception:
                        eb.roll = snap["roll"]
                else:
                    eb.roll = snap["roll"]
                for flag in (
                    "use_deform",
                    "use_inherit_rotation",
                    "inherit_scale",
                    "use_local_location",
                    "use_relative_parent",
                    "envelope_distance",
                    "envelope_weight",
                    "head_radius",
                    "tail_radius",
                    "bbone_segments",
                ):
                    try:
                        setattr(eb, flag, snap[flag])
                    except Exception:
                        pass
                created_ebs[dst_name] = eb
                merged_dst_names.append(dst_name)

            # Pass B: assign parents & use_connect
            for snap in bone_snaps:
                eb = created_ebs.get(snap["dst_name"])
                if eb is None:
                    continue
                parent_dst = snap["parent_dst"]
                if parent_dst:
                    parent_eb = dst_ebs.get(parent_dst)
                    if parent_eb is not None and parent_eb != eb:
                        eb.parent = parent_eb
                        if snap["use_connect"] and (eb.head - parent_eb.tail).length < 1e-4:
                            eb.use_connect = True
        finally:
            _enter_object_mode()
            _restore_visibility(base_armature, prev_base_vis)

        base_bones.update(merged_dst_names)

        # 6) Restore bone collections (Blender 4.x/5.x) or layers (3.x)
        if has_bone_collections:
            for dst_name in merged_dst_names:
                cnames = col_snaps.get(dst_name)
                if not cnames:
                    continue
                dst_bone = base_armature.data.bones.get(dst_name)
                if dst_bone is None:
                    continue
                for cname in cnames:
                    bcol = base_armature.data.collections.get(cname)
                    if bcol is None:
                        try:
                            bcol = base_armature.data.collections.new(cname)
                        except Exception:
                            bcol = None
                    if bcol is not None:
                        try:
                            bcol.assign(dst_bone)
                        except Exception:
                            pass
        else:
            for dst_name in merged_dst_names:
                lv = layer_snaps.get(dst_name)
                dst_bone = base_armature.data.bones.get(dst_name)
                if lv is not None and dst_bone is not None and hasattr(dst_bone, "layers"):
                    try:
                        dst_bone.layers = lv
                    except Exception:
                        pass

        # Ensure custom_shape objects are stored safely in hidden MV_BoneShapes collection
        if keep_shape_objects:
            shapes_col = _get_or_create_collection("MV_BoneShapes", hidden=True)
            for s_obj in keep_shape_objects:
                if s_obj.name not in shapes_col.objects:
                    try:
                        shapes_col.objects.link(s_obj)
                    except Exception:
                        pass

        # 7) Restore PoseBone properties & constraints
        merged_constraint_count = 0
        if base_armature.pose is not None:
            for dst_name in merged_dst_names:
                p_info = pose_snaps.get(dst_name)
                dst_pb = base_armature.pose.bones.get(dst_name)
                if p_info is None or dst_pb is None:
                    continue
                for attr, val in p_info["scalars"].items():
                    try:
                        setattr(dst_pb, attr, val)
                    except Exception:
                        pass
                for attr, val in p_info["vectors"].items():
                    try:
                        setattr(dst_pb, attr, val)
                    except Exception:
                        pass
                if "custom_shape" in p_info:
                    try:
                        dst_pb.custom_shape = p_info["custom_shape"]
                    except Exception:
                        pass
                t_name = p_info.get("custom_shape_transform_name")
                if t_name:
                    t_pb = base_armature.pose.bones.get(t_name)
                    if t_pb is not None:
                        try:
                            dst_pb.custom_shape_transform = t_pb
                        except Exception:
                            pass
                for c_snap in p_info["constraints"]:
                    try:
                        new_con = dst_pb.constraints.new(type=c_snap["type"])
                        if c_snap.get("name"):
                            new_con.name = c_snap["name"]
                        if "target" in c_snap and hasattr(new_con, "target"):
                            new_con.target = c_snap["target"]
                        if "subtarget" in c_snap and hasattr(new_con, "subtarget") and c_snap["subtarget"]:
                            new_con.subtarget = c_snap["subtarget"]
                        for pid, val in c_snap["props"].items():
                            try:
                                setattr(new_con, pid, val)
                            except Exception:
                                pass
                        merged_constraint_count += 1
                    except Exception as exc:
                        warnings.append(
                            f"Failed to copy constraint '{c_snap.get('name')}' ({c_snap.get('type')}) onto bone '{dst_name}': {exc}"
                        )

        # 8) Restore snapshotted bone drivers onto base_armature
        retargeted_drivers = 0
        for d_snap in driver_snaps:
            target_owner = base_armature if d_snap["owner_kind"] == "object" else base_armature.data
            if target_owner.animation_data is None:
                target_owner.animation_data_create()
            existing_keys = {
                (fc.data_path, int(fc.array_index))
                for fc in target_owner.animation_data.drivers
            }
            key = (d_snap["data_path"], d_snap["array_index"])
            if key in existing_keys:
                continue
            try:
                if d_snap["array_index"] >= 0:
                    try:
                        new_fc = target_owner.driver_add(d_snap["data_path"], d_snap["array_index"])
                    except TypeError:
                        new_fc = target_owner.driver_add(d_snap["data_path"])
                else:
                    new_fc = target_owner.driver_add(d_snap["data_path"])
                if isinstance(new_fc, list):
                    new_fc = new_fc[0]
                drv = new_fc.driver
                drv.type = d_snap["type"]
                drv.use_self = d_snap["use_self"]
                if d_snap["type"] == "SCRIPTED":
                    drv.expression = d_snap["expression"]
                for v_snap in d_snap["variables"]:
                    new_var = drv.variables.new()
                    new_var.name = v_snap["name"]
                    new_var.type = v_snap["type"]
                    for t_idx, t_snap in enumerate(v_snap["targets"]):
                        if t_idx >= len(new_var.targets):
                            break
                        nt = new_var.targets[t_idx]
                        try:
                            nt.id_type = t_snap["id_type"]
                        except Exception:
                            pass
                        nt.id = t_snap["id"]
                        if t_snap["data_path"]:
                            nt.data_path = t_snap["data_path"]
                        if t_snap["bone_target"]:
                            nt.bone_target = t_snap["bone_target"]
                        for attr in ("transform_type", "transform_space", "rotation_mode", "context_property"):
                            val = t_snap.get(attr)
                            if val is not None and hasattr(nt, attr):
                                try:
                                    setattr(nt, attr, val)
                                except Exception:
                                    pass
                retargeted_drivers += 1
            except Exception as exc:
                warnings.append(f"Failed to copy driver '{d_snap['data_path']}' to base armature: {exc}")
    else:
        merged_constraint_count = 0
        retargeted_drivers = 0

    # 9) Retarget ALL drivers referencing app_arm on kept part meshes, physics helpers, and base_armature
    retargeted_drivers += _retarget_drivers_on_objects(
        [*kept_part_meshes, *physics_helpers, base_armature],
        app_arm,
        base_armature,
        bone_remap,
    )
    return merged_dst_names, merged_constraint_count, retargeted_drivers


# ---------------------------------------------------------------------------
# Subcommands: extract, assemble, verify
# ---------------------------------------------------------------------------

def _cmd_extract(args: argparse.Namespace) -> int:
    requested = [s.strip() for s in args.objects.split(",") if s.strip()]
    if not requested:
        payload = {
            "ok": False,
            "errorCode": "NO_OBJECTS_SPECIFIED",
            "error": "At least one object name must be specified via --objects",
        }
        print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
        return 2

    by_name = {obj.name: obj for obj in bpy.data.objects}
    missing = [name for name in requested if name not in by_name]
    if missing:
        payload = {
            "ok": False,
            "errorCode": "OBJECTS_NOT_FOUND",
            "error": f"Requested object(s) not found in .blend: {', '.join(missing)}",
            "missingObjects": missing,
        }
        print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
        return 2

    roots = [by_name[name] for name in requested]
    keep_objs = _collect_object_dependencies(roots, include_armature=not args.no_armature)
    for obj in keep_objs:
        if _DRIVER_SOURCE in obj:
            del obj[_DRIVER_SOURCE]
    for source, _ in _mesh_driver_inputs(keep_objs):
        if source in keep_objs and source not in roots:
            source[_DRIVER_SOURCE] = source.name

    saved_world: Dict[str, Any] = {}
    for obj in keep_objs:
        if obj.parent is not None and obj.parent not in keep_objs:
            saved_world[obj.name] = obj.matrix_world.copy()
            obj.parent = None
            obj.matrix_world = saved_world[obj.name]

    _remember_key_sources(keep_objs)
    for obj in list(bpy.data.objects):
        if obj not in keep_objs:
            bpy.data.objects.remove(obj, do_unlink=True)

    scene = bpy.context.scene
    _cleanup_empty_collections(scene.collection)

    scene_obj_names = {o.name for o in scene.objects}
    for obj in keep_objs:
        if obj.name not in scene_obj_names:
            scene.collection.objects.link(obj)
        try:
            obj.hide_viewport = False
            obj.hide_render = False
        except Exception:
            pass

    used_images = _collect_material_images(list(keep_objs))
    packed_count, missing_images = _pack_or_absolutize_images(
        list(used_images), pack_images=not args.no_pack_images
    )

    _purge_orphans()

    out_path = os.path.abspath(args.out)
    src_path = os.path.abspath(bpy.data.filepath) if bpy.data.filepath else ""
    if src_path and os.path.normcase(out_path) == os.path.normcase(src_path):
        payload = {
            "ok": False,
            "errorCode": "OVERWRITE_FORBIDDEN",
            "error": "Output .blend path must never overwrite the source .blend",
        }
        print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
        return 2

    out_dir = os.path.dirname(out_path)
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)

    bpy.ops.wm.save_as_mainfile(filepath=out_path, copy=True, compress=True)

    kept_meshes = [o for o in bpy.data.objects if o.type == "MESH"]
    kept_armatures = [o for o in bpy.data.objects if o.type == "ARMATURE"]
    shape_key_counts = {
        o.name: (len(o.data.shape_keys.key_blocks) if getattr(o.data, "shape_keys", None) else 0)
        for o in kept_meshes
        if o.data is not None
    }

    payload = {
        "ok": True,
        "mode": "extract",
        "schemaVersion": 1,
        "blenderVersion": bpy.app.version_string,
        "sourceBlend": bpy.data.filepath,
        "outputPath": out_path,
        "fileSize": os.path.getsize(out_path) if os.path.isfile(out_path) else 0,
        "requestedObjects": requested,
        "extractedMeshes": [o.name for o in kept_meshes],
        "extractedArmatures": [o.name for o in kept_armatures],
        "vertexCount": sum(len(o.data.vertices) for o in kept_meshes if o.data is not None),
        "faceCount": sum(len(o.data.polygons) for o in kept_meshes if o.data is not None),
        "shapeKeyCounts": shape_key_counts,
        "packedImageCount": packed_count,
        "missingImages": missing_images,
    }
    print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
    return 0


def _pick_primary_armature(objects: Sequence["bpy.types.Object"]) -> Optional["bpy.types.Object"]:
    armatures = [o for o in objects if o.type == "ARMATURE" and o.data is not None]
    if not armatures:
        return None
    armatures.sort(key=lambda a: len(a.data.bones), reverse=True)
    return armatures[0]


def _cmd_assemble(args: argparse.Namespace) -> int:
    part_paths = [os.path.abspath(p) for p in args.parts if p and p.strip()]
    if not part_paths:
        payload = {
            "ok": False,
            "errorCode": "NO_PARTS_SPECIFIED",
            "error": "At least one --part .blend path is required",
        }
        print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
        return 2

    try:
        recipe = load_recipe_config(
            args.recipe_json,
            cli_hide_base_objects=args.hide_base_objects,
            cli_armature_merge_policy=args.armature_merge_policy,
            cli_preserve_physics_helpers=bool(args.preserve_physics_helpers),
        )
    except Exception as exc:
        print("MV_ASSEMBLY_RESULT:" + json.dumps({
            "ok": False,
            "errorCode": "INVALID_RECIPE",
            "error": f"Failed to load assembly recipe: {exc}",
        }, ensure_ascii=False), flush=True)
        return 2

    out_path = os.path.abspath(args.out)
    protected = {os.path.normcase(os.path.abspath(bpy.data.filepath))} if bpy.data.filepath else set()
    for p in part_paths:
        protected.add(os.path.normcase(p))
    if os.path.normcase(out_path) in protected:
        payload = {
            "ok": False,
            "errorCode": "OVERWRITE_FORBIDDEN",
            "error": "Output .blend path must not overwrite the base or any part .blend",
        }
        print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
        return 2

    # Eagerly validate requested hook paths before modifying scene state
    hooks_cfg = recipe["hooks"]
    try:
        for stage in ("preMerge", "postMerge", "postVerify"):
            if hooks_cfg.get(stage):
                resolve_hook_path(hooks_cfg[stage], args.hooks_dir)
    except ValueError as exc:
        print("MV_ASSEMBLY_RESULT:" + json.dumps({
            "ok": False,
            "errorCode": "INVALID_HOOK",
            "error": str(exc),
        }, ensure_ascii=False), flush=True)
        return 2

    merge_policy: str = recipe["armatureMergePolicy"]
    bone_remap: Dict[str, str] = recipe["boneRemapMap"]
    preserve_physics: bool = recipe["preservePhysicsHelpers"]

    scene = bpy.context.scene
    base_col_map = _build_collection_map(scene)
    base_armature = _pick_primary_armature(list(bpy.data.objects))
    base_bones: Set[str] = (
        {b.name for b in base_armature.data.bones}
        if base_armature is not None and base_armature.data is not None
        else set()
    )

    warnings: List[str] = []
    hook_results: List[Dict[str, Any]] = []

    if hooks_cfg.get("preMerge"):
        try:
            h_res = _run_hook(
                "preMerge",
                hooks_cfg["preMerge"],
                args.hooks_dir,
                {
                    "stage": "preMerge",
                    "bpy": bpy,
                    "blendPath": bpy.data.filepath,
                    "outputPath": out_path,
                    "baseArmature": base_armature.name if base_armature else None,
                    "partPaths": list(part_paths),
                    "protectedPaths": sorted(protected),
                    "recipe": recipe["raw"],
                    "warnings": warnings,
                },
                warnings,
            )
            hook_results.append(h_res)
            if not h_res.get("ok"):
                print("MV_ASSEMBLY_RESULT:" + json.dumps({
                    "ok": False,
                    "errorCode": "HOOK_FAILED",
                    "error": h_res.get("error") or "preMerge hook failed",
                    "hookResults": hook_results,
                }, ensure_ascii=False), flush=True)
                return 2
        except Exception as exc:
            print("MV_ASSEMBLY_RESULT:" + json.dumps({
                "ok": False,
                "errorCode": "HOOK_FAILED",
                "error": f"preMerge hook failed: {exc}",
            }, ensure_ascii=False), flush=True)
            return 2

    # Optionally hide base meshes being replaced (global + per-slot + CLI)
    hidden_base: List[str] = []
    to_hide = set(recipe["hideBaseObjects"])
    if to_hide:
        for obj in bpy.data.objects:
            if obj.name in to_hide:
                obj.hide_viewport = True
                obj.hide_render = True
                hidden_base.append(obj.name)

    base_meshes = [
        o.name
        for o in bpy.data.objects
        if o.type == "MESH" and not _is_helper_mesh(o, base_col_map.get(o.name, []))
    ]

    assembled_col = _get_or_create_collection("MV_AssembledParts", hidden=False)
    physics_col: Optional["bpy.types.Collection"] = None

    assembled_parts_report: List[Dict[str, Any]] = []
    assembled_mesh_names: List[str] = []
    merged_bone_names: List[str] = []
    merged_constraint_count = 0
    retargeted_driver_count = 0
    preserved_physics_names: List[str] = []
    keep_shape_objects: Set["bpy.types.Object"] = set()

    base_by_name = {o.name: o for o in scene.objects if o.type == "MESH"}
    for part_path in part_paths:
        if not os.path.isfile(part_path):
            payload = {
                "ok": False,
                "errorCode": "PART_NOT_FOUND",
                "error": f"Part .blend file not found: {part_path}",
            }
            print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
            return 2

        before_objs = set(bpy.data.objects)
        with bpy.data.libraries.load(part_path, link=False) as (data_from, data_to):
            data_to.objects = list(data_from.objects)

        appended_objs = [o for o in bpy.data.objects if o not in before_objs]
        inputs = list(_mesh_driver_inputs(appended_objs))
        for source in list(appended_objs):
            name = source.get(_DRIVER_SOURCE)
            if not isinstance(name, str) or source.type != "MESH":
                continue
            paths = [path for obj, path in inputs if obj == source]
            if not paths:
                continue
            base = base_by_name.get(name)
            try:
                if base is None:
                    raise ValueError("missing base mesh")
                for path in paths:
                    if path:
                        base.path_resolve(path)
            except (ValueError, TypeError) as exc:
                print("MV_ASSEMBLY_RESULT:" + json.dumps({
                    "ok": False, "errorCode": "DRIVER_SOURCE_MISMATCH",
                    "error": f"Cannot bind part driver to base mesh {name!r}: {exc}",
                }, ensure_ascii=False), flush=True)
                return 2
            source.user_remap(base)
            appended_objs.remove(source)
            bpy.data.objects.remove(source, do_unlink=True)
            inputs = list(_mesh_driver_inputs(appended_objs))

        kept_part_meshes: List["bpy.types.Object"] = []
        appended_armatures: List["bpy.types.Object"] = []
        kept_physics_helpers: List["bpy.types.Object"] = []
        discarded_helpers: List["bpy.types.Object"] = []

        for obj in appended_objs:
            if obj.type == "ARMATURE":
                appended_armatures.append(obj)
            elif obj.type == "MESH" and not _is_helper_mesh(obj):
                kept_part_meshes.append(obj)
            elif preserve_physics and _is_physics_helper(obj):
                kept_physics_helpers.append(obj)
            else:
                discarded_helpers.append(obj)

        # Link hierarchy so world matrices evaluate cleanly
        for obj in appended_objs:
            if obj.name not in assembled_col.objects:
                assembled_col.objects.link(obj)
        bpy.context.view_layer.update()

        part_world = {obj: obj.matrix_world.copy() for obj in kept_part_meshes}
        arm_world = {arm: arm.matrix_world.copy() for arm in appended_armatures}
        phys_world = {ph: ph.matrix_world.copy() for ph in kept_physics_helpers}

        # Apply boneRemapMap to vertex groups on kept part meshes
        if bone_remap:
            for obj in kept_part_meshes:
                _remap_vertex_groups(obj, bone_remap)

        # Determine which appended armatures are actually bound to part meshes
        bound_app_arms: Set["bpy.types.Object"] = set()
        for obj in kept_part_meshes:
            p_arm = _find_armature_obj(obj)
            if p_arm is not None and p_arm in appended_armatures:
                bound_app_arms.add(p_arm)

        # For merge_incremental_bones: merge missing bones BEFORE rebinding/deleting app_arm
        if base_armature is not None and merge_policy == "merge_incremental_bones":
            for app_arm in appended_armatures:
                if app_arm not in bound_app_arms and len(bound_app_arms) > 0:
                    continue
                m_names, m_cons, r_drvs = _merge_armature_bones(
                    base_armature=base_armature,
                    app_arm=app_arm,
                    base_bones=base_bones,
                    bone_remap=bone_remap,
                    kept_part_meshes=kept_part_meshes,
                    physics_helpers=kept_physics_helpers,
                    keep_shape_objects=keep_shape_objects,
                    warnings=warnings,
                )
                merged_bone_names.extend(m_names)
                merged_constraint_count += m_cons
                retargeted_driver_count += r_drvs

        part_mesh_entries: List[Dict[str, Any]] = []
        rebound_rigs: Set["bpy.types.Object"] = set()
        used_appended_armatures: Set["bpy.types.Object"] = set()

        for obj in kept_part_meshes:
            try:
                _restore_key_sources(obj, base_by_name, warnings)
            except (TypeError, ValueError) as exc:
                print("MV_ASSEMBLY_RESULT:" + json.dumps({
                    "ok": False, "errorCode": "KEY_SOURCE_MISMATCH", "error": str(exc),
                }, ensure_ascii=False), flush=True)
                return 2
            try:
                obj.hide_viewport = False
                obj.hide_render = False
            except Exception:
                pass

            vg_names = [vg.name for vg in obj.vertex_groups]
            matched = [vg for vg in vg_names if vg in base_bones]
            unmatched = [vg for vg in vg_names if vg not in base_bones]
            coverage = (len(matched) / len(vg_names)) if vg_names else 1.0

            bound_armature_name: Optional[str] = None
            part_orig_arm = _find_armature_obj(obj)

            if merge_policy == "keep_separate" and part_orig_arm is not None and part_orig_arm in appended_armatures:
                if part_orig_arm.name not in assembled_col.objects:
                    assembled_col.objects.link(part_orig_arm)
                if base_armature is not None and part_orig_arm.parent is None:
                    w_arm = arm_world[part_orig_arm]
                    part_orig_arm.parent = base_armature
                    try:
                        part_orig_arm.matrix_parent_inverse = base_armature.matrix_world.inverted()
                    except Exception:
                        pass
                    part_orig_arm.matrix_world = w_arm
                used_appended_armatures.add(part_orig_arm)
                bound_armature_name = part_orig_arm.name
            elif base_armature is not None and (len(matched) > 0 or len(vg_names) == 0 or part_orig_arm is not None):
                if part_orig_arm is not None:
                    rebound_rigs.add(part_orig_arm)
                world_mat = part_world[obj]
                obj.parent = base_armature
                try:
                    obj.matrix_parent_inverse = base_armature.matrix_world.inverted()
                except Exception:
                    pass
                obj.matrix_world = world_mat

                arm_mods = [m for m in obj.modifiers if m.type == "ARMATURE"]
                if arm_mods:
                    for m in arm_mods:
                        m.object = base_armature
                else:
                    arm_mod = obj.modifiers.new(name="Armature", type="ARMATURE")
                    arm_mod.object = base_armature
                bound_armature_name = base_armature.name

                if unmatched:
                    warnings.append(
                        f"Part mesh '{obj.name}' has {len(unmatched)} vertex group(s) not present in base armature '{base_armature.name}'"
                    )
            elif part_orig_arm is not None:
                if part_orig_arm.name not in assembled_col.objects:
                    assembled_col.objects.link(part_orig_arm)
                used_appended_armatures.add(part_orig_arm)
                bound_armature_name = part_orig_arm.name

            sk = getattr(obj.data, "shape_keys", None) if obj.data is not None else None
            assembled_mesh_names.append(obj.name)
            part_mesh_entries.append(
                {
                    "objectName": obj.name,
                    "vertexCount": len(obj.data.vertices) if obj.data else 0,
                    "faceCount": len(obj.data.polygons) if obj.data else 0,
                    "materialCount": len(obj.material_slots),
                    "shapeKeyCount": len(sk.key_blocks) if sk is not None else 0,
                    "vertexGroupCount": len(vg_names),
                    "matchedBoneCount": len(matched),
                    "unmatchedVertexGroupCount": len(unmatched),
                    "unmatchedVertexGroups": unmatched[:32],
                    "boneCoverage": round(coverage, 4),
                    "boundArmature": bound_armature_name,
                }
            )

        # Preserve physics helpers in MV_AssembledPhysics when requested
        if preserve_physics and kept_physics_helpers:
            if physics_col is None:
                physics_col = _get_or_create_collection("MV_AssembledPhysics", hidden=False)
            for ph in kept_physics_helpers:
                try:
                    if ph.name not in physics_col.objects:
                        physics_col.objects.link(ph)
                    if ph.name in assembled_col.objects:
                        assembled_col.objects.unlink(ph)
                except Exception:
                    pass
                if base_armature is not None and ph.parent in rebound_rigs:
                    w_ph = phys_world[ph]
                    old_pb = ph.parent_bone
                    ph.parent = base_armature
                    if old_pb:
                        ph.parent_bone = bone_remap.get(old_pb, old_pb)
                    try:
                        ph.matrix_parent_inverse = base_armature.matrix_world.inverted()
                    except Exception:
                        pass
                    ph.matrix_world = w_ph
                preserved_physics_names.append(ph.name)

        # Cleanly remove discarded helpers (never remove custom_shape objects used by merged bones!)
        for helper in discarded_helpers:
            if helper in keep_shape_objects:
                continue
            try:
                bpy.data.objects.remove(helper, do_unlink=True)
            except Exception:
                pass
        for arm in appended_armatures:
            if arm not in used_appended_armatures:
                if arm in rebound_rigs and base_armature is not None:
                    arm.user_remap(base_armature)
                try:
                    bpy.data.objects.remove(arm, do_unlink=True)
                except Exception:
                    pass

        assembled_parts_report.append(
            {
                "partBlend": part_path,
                "meshCount": len(part_mesh_entries),
                "meshes": part_mesh_entries,
            }
        )

    if hooks_cfg.get("postMerge"):
        try:
            h_res = _run_hook(
                "postMerge",
                hooks_cfg["postMerge"],
                args.hooks_dir,
                {
                    "stage": "postMerge",
                    "bpy": bpy,
                    "blendPath": bpy.data.filepath,
                    "outputPath": out_path,
                    "baseArmature": base_armature.name if base_armature else None,
                    "assembledMeshes": list(assembled_mesh_names),
                    "mergedBoneNames": list(merged_bone_names),
                    "preservedPhysicsHelpers": list(preserved_physics_names),
                    "protectedPaths": sorted(protected),
                    "recipe": recipe["raw"],
                    "warnings": warnings,
                },
                warnings,
            )
            hook_results.append(h_res)
            if not h_res.get("ok"):
                print("MV_ASSEMBLY_RESULT:" + json.dumps({
                    "ok": False,
                    "errorCode": "HOOK_FAILED",
                    "error": h_res.get("error") or "postMerge hook failed",
                    "hookResults": hook_results,
                }, ensure_ascii=False), flush=True)
                return 2
        except Exception as exc:
            print("MV_ASSEMBLY_RESULT:" + json.dumps({
                "ok": False,
                "errorCode": "HOOK_FAILED",
                "error": f"postMerge hook failed: {exc}",
            }, ensure_ascii=False), flush=True)
            return 2

    all_kept_meshes = [o for o in bpy.data.objects if o.type == "MESH"]
    used_images = _collect_material_images(all_kept_meshes)
    packed_count, missing_images = _pack_or_absolutize_images(
        list(used_images), pack_images=not args.no_pack_images
    )
    _purge_orphans()

    out_dir = os.path.dirname(out_path)
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)

    bpy.ops.wm.save_as_mainfile(filepath=out_path, copy=True, compress=True)

    payload = {
        "ok": True,
        "mode": "assemble",
        "schemaVersion": 1,
        "blenderVersion": bpy.app.version_string,
        "baseBlend": bpy.data.filepath,
        "outputPath": out_path,
        "fileSize": os.path.getsize(out_path) if os.path.isfile(out_path) else 0,
        "armatureMergePolicy": merge_policy,
        "baseArmature": base_armature.name if base_armature else None,
        "baseBoneCount": len(base_bones),
        "mergedBoneCount": len(merged_bone_names),
        "mergedBoneNames": merged_bone_names,
        "mergedBones": merged_bone_names,
        "mergedConstraintCount": merged_constraint_count,
        "retargetedDriverCount": retargeted_driver_count,
        "baseMeshes": base_meshes,
        "hiddenBaseObjects": hidden_base,
        "assembledMeshes": assembled_mesh_names,
        "preservedPhysicsHelperCount": len(preserved_physics_names),
        "preservedPhysicsHelpers": preserved_physics_names[:128],
        "parts": assembled_parts_report,
        "packedImageCount": packed_count,
        "missingImages": missing_images,
        "hookResults": hook_results,
        "warnings": warnings,
    }
    print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
    return 0


# ---------------------------------------------------------------------------
# Pass-2 Consistency Verification
# ---------------------------------------------------------------------------

def _evaluate_meshes_sanity(
    meshes: Sequence["bpy.types.Object"],
) -> Tuple[int, Optional[Dict[str, List[float]]], float]:
    """Evaluate all meshes through depsgraph; return (nan_vert_count, world_bounds, radius)."""
    depsgraph = bpy.context.evaluated_depsgraph_get()
    depsgraph.update()

    nan_count = 0
    min_x = min_y = min_z = float("inf")
    max_x = max_y = max_z = float("-inf")
    any_vert = False

    for obj in meshes:
        eval_obj = obj.evaluated_get(depsgraph)
        eval_mesh = None
        try:
            eval_mesh = eval_obj.to_mesh()
            mat = eval_obj.matrix_world
            for v in eval_mesh.vertices:
                co = mat @ v.co
                if not (math.isfinite(co.x) and math.isfinite(co.y) and math.isfinite(co.z)):
                    nan_count += 1
                    continue
                any_vert = True
                if co.x < min_x:
                    min_x = co.x
                if co.y < min_y:
                    min_y = co.y
                if co.z < min_z:
                    min_z = co.z
                if co.x > max_x:
                    max_x = co.x
                if co.y > max_y:
                    max_y = co.y
                if co.z > max_z:
                    max_z = co.z
        finally:
            if eval_mesh is not None:
                eval_obj.to_mesh_clear()

    if not any_vert:
        return nan_count, None, 0.0

    bounds = {
        "min": [round(min_x, 5), round(min_y, 5), round(min_z, 5)],
        "max": [round(max_x, 5), round(max_y, 5), round(max_z, 5)],
    }
    radius = Vector((max_x - min_x, max_y - min_y, max_z - min_z)).length * 0.5
    return nan_count, bounds, radius


def _audit_all_drivers(warnings: Optional[List[str]] = None) -> Tuple[int, List[Dict[str, str]]]:
    """Audit every driver across objects, meshes, shape_keys, and armatures.

    Extracted L2 part `.blend` files legitimately defer external `KEY` datablock
    targets in `_mv_key_sources_v1` until assembly restores them onto the base mesh.
    Those deferred targets emit a warning instead of failing Pass-2 verification;
    once assembled (when `_mv_key_sources_v1` is removed), every driver is audited strictly.
    """
    checked = 0
    broken: List[Dict[str, str]] = []
    seen_anims: Set[int] = set()
    deferred_count = 0

    for obj in bpy.data.objects:
        deferred_key_paths: Set[str] = set()
        raw_ks = obj.get("_mv_key_sources_v1")
        if raw_ks:
            try:
                parsed_ks = json.loads(raw_ks)
                if isinstance(parsed_ks, list):
                    for entry in parsed_ks:
                        if isinstance(entry, dict) and entry.get("path"):
                            deferred_key_paths.add(str(entry["path"]))
            except Exception:
                pass

        owner_entries: List[Tuple[str, Any]] = [(obj.name, obj)]
        if obj.data is not None:
            owner_entries.append((f"{obj.name}.data", obj.data))
            sk = getattr(obj.data, "shape_keys", None)
            if sk is not None:
                owner_entries.append((f"{obj.name}.shape_keys", sk))

        for owner_label, owner in owner_entries:
            anim = getattr(owner, "animation_data", None)
            if anim is None or not getattr(anim, "drivers", None):
                continue
            anim_id = id(anim)
            if anim_id in seen_anims:
                continue
            seen_anims.add(anim_id)

            for fc in anim.drivers:
                checked += 1
                drv = fc.driver
                dp = str(fc.data_path or "")
                expr = str(getattr(drv, "expression", "") or "")
                reason: Optional[str] = None

                # Check whether all missing targets on this fcurve are explicitly deferred L2 KEY refs
                vars_list = list(getattr(drv, "variables", ()))
                is_deferred_key = False
                if deferred_key_paths and vars_list:
                    all_missing_are_deferred = True
                    saw_missing_deferred = False
                    for var in vars_list:
                        for t in getattr(var, "targets", ()):
                            if getattr(t, "id", None) is None:
                                if (
                                    getattr(t, "id_type", None) == "KEY"
                                    and getattr(t, "data_path", "") in deferred_key_paths
                                ):
                                    saw_missing_deferred = True
                                else:
                                    all_missing_are_deferred = False
                    is_deferred_key = saw_missing_deferred and all_missing_are_deferred

                # Owner data path sanity
                if not dp:
                    reason = "empty_owner_data_path"
                else:
                    try:
                        owner.path_resolve(dp)
                    except (ValueError, TypeError, KeyError, AttributeError):
                        reason = f"invalid_owner_data_path:{dp}"

                if reason is None and getattr(drv, "type", "") == "SCRIPTED":
                    syn_err = _check_driver_expression_syntax(expr)
                    if syn_err is not None:
                        reason = syn_err

                if reason is None:
                    for var in vars_list:
                        for t in getattr(var, "targets", ()):
                            tid = getattr(t, "id", None)
                            if tid is None:
                                if (
                                    is_deferred_key
                                    and getattr(t, "id_type", None) == "KEY"
                                    and getattr(t, "data_path", "") in deferred_key_paths
                                ):
                                    deferred_count += 1
                                    continue
                                reason = f"missing_target_id:var={var.name}"
                                break
                            if getattr(tid, "type", None) == "ARMATURE" and getattr(tid, "data", None) is not None:
                                b_tgt = getattr(t, "bone_target", "")
                                if b_tgt and b_tgt not in tid.data.bones:
                                    reason = f"missing_target_bone:{b_tgt}"
                                    break
                            if getattr(var, "type", "") == "SINGLE_PROP":
                                t_dp = getattr(t, "data_path", "")
                                if not t_dp:
                                    reason = f"empty_target_data_path:var={var.name}"
                                    break
                                try:
                                    tid.path_resolve(t_dp)
                                except (ValueError, TypeError, KeyError, AttributeError):
                                    reason = f"invalid_data_path:{t_dp}"
                                    break
                        if reason is not None:
                            break

                if reason is None and not getattr(drv, "is_valid", True) and not is_deferred_key:
                    reason = "driver_invalid"

                if reason is not None:
                    broken.append(
                        {
                            "owner": owner_label,
                            "dataPath": dp,
                            "expression": expr,
                            "reason": reason,
                        }
                    )

    if deferred_count > 0 and warnings is not None:
        warnings.append(
            f"{deferred_count} driver target(s) deferred to base mesh via _mv_key_sources_v1 until assembly"
        )

    return checked, broken


def _audit_shape_keys(meshes: Sequence["bpy.types.Object"]) -> List[Dict[str, str]]:
    """Audit shape key Basis presence, finite coordinates, and non-zero depsgraph evaluation."""
    errors: List[Dict[str, str]] = []
    depsgraph = bpy.context.evaluated_depsgraph_get()

    for obj in meshes:
        mesh = obj.data
        sk = getattr(mesh, "shape_keys", None) if mesh is not None else None
        if sk is None or not sk.key_blocks:
            continue

        key_blocks = list(sk.key_blocks)
        for kb in key_blocks:
            for pt in kb.data:
                if not (math.isfinite(pt.co.x) and math.isfinite(pt.co.y) and math.isfinite(pt.co.z)):
                    errors.append(
                        {
                            "objectName": obj.name,
                            "shapeKey": kb.name,
                            "reason": "non_finite_coordinates",
                        }
                    )
                    break

        # Sample-evaluate up to 32 non-basis shape keys
        non_basis = [kb for kb in key_blocks[1:33]]
        if not non_basis:
            continue

        for kb in non_basis:
            orig_val = float(kb.value)
            orig_mute = bool(kb.mute)
            # Skip driver-controlled keys to avoid fighting live driver values
            has_driver = False
            if sk.animation_data and sk.animation_data.drivers:
                kb_path = kb.path_from_id("value")
                has_driver = any(fc.data_path == kb_path for fc in sk.animation_data.drivers)
            if has_driver:
                continue
            test_val = float(kb.slider_max) if kb.slider_max > 0.0 else 1.0
            test_val = min(1.0, test_val)
            try:
                kb.mute = False
                kb.value = test_val
                depsgraph.update()
                eval_obj = obj.evaluated_get(depsgraph)
                eval_mesh = eval_obj.to_mesh()
                try:
                    for v in eval_mesh.vertices:
                        if not (math.isfinite(v.co.x) and math.isfinite(v.co.y) and math.isfinite(v.co.z)):
                            errors.append(
                                {
                                    "objectName": obj.name,
                                    "shapeKey": kb.name,
                                    "reason": "nan_inf_on_eval",
                                }
                            )
                            break
                finally:
                    eval_obj.to_mesh_clear()
            except Exception as exc:
                errors.append(
                    {
                        "objectName": obj.name,
                        "shapeKey": kb.name,
                        "reason": f"eval_error:{exc}",
                    }
                )
            finally:
                kb.value = orig_val
                kb.mute = orig_mute
        depsgraph.update()

    return errors


def _discover_pose_test_bones(
    arm_obj: "bpy.types.Object",
    explicit_bones: Sequence[str],
) -> List[str]:
    if explicit_bones:
        return list(explicit_bones)
    if arm_obj.pose is None or not arm_obj.pose.bones:
        return []

    by_lower = {pb.name.lower(): pb.name for pb in arm_obj.pose.bones}
    picked: List[str] = []
    seen: Set[str] = set()

    for cand in POSE_TEST_BONE_CANDIDATES:
        actual = by_lower.get(cand)
        if actual and actual not in seen:
            picked.append(actual)
            seen.add(actual)
            if len(picked) >= 4:
                return picked

    # Also try one hair bone if present
    for pb in arm_obj.pose.bones:
        nl = pb.name.lower()
        if any(kw in nl for kw in HAIR_BONE_KEYWORDS) and pb.name not in seen:
            picked.append(pb.name)
            seen.add(pb.name)
            break

    if not picked:
        for pb in arm_obj.pose.bones:
            if pb.parent is not None:
                return [pb.name]
        return [arm_obj.pose.bones[0].name]
    return picked


def _collect_owner_driver_signatures(obj: "bpy.types.Object") -> List[Tuple[str, str]]:
    sigs: List[Tuple[str, str]] = []
    for owner in (obj, obj.data, getattr(obj.data, "shape_keys", None)):
        anim = getattr(owner, "animation_data", None)
        if anim is None or not getattr(anim, "drivers", None):
            continue
        for fc in anim.drivers:
            sigs.append((str(fc.data_path or ""), str(getattr(fc.driver, "expression", "") or "")))
    sigs.sort()
    return sigs


def _compare_with_reference_blend(
    ref_path: str,
    current_meshes: Sequence["bpy.types.Object"],
    tolerance: float,
) -> Dict[str, Any]:
    """Compare current non-helper meshes against a reference `.blend` in isolation."""
    abs_ref = os.path.abspath(ref_path)
    report: Dict[str, Any] = {
        "referencePath": abs_ref,
        "vertexCountMatch": True,
        "topologyMatch": True,
        "uvMatch": True,
        "weightMatch": True,
        "shapeKeyMatch": True,
        "driverMatch": True,
        "maxVertexDelta": 0.0,
        "tolerance": tolerance,
        "mismatches": [],
    }
    if not os.path.isfile(abs_ref):
        report["vertexCountMatch"] = False
        report["topologyMatch"] = False
        report["uvMatch"] = False
        report["weightMatch"] = False
        report["shapeKeyMatch"] = False
        report["driverMatch"] = False
        report["mismatches"].append(f"Reference .blend not found: {abs_ref}")
        return report

    cur_blend = os.path.abspath(bpy.data.filepath) if bpy.data.filepath else ""
    if cur_blend and os.path.normcase(abs_ref) == os.path.normcase(cur_blend):
        # Blender forbids libraries.load() against the currently open blend file;
        # the file is trivially bit-identical to itself.
        return report

    before_objs = set(bpy.data.objects)
    before_meshes = set(bpy.data.meshes)
    before_armatures = set(bpy.data.armatures)
    before_mats = set(bpy.data.materials)
    before_imgs = set(bpy.data.images)

    ref_objs: List["bpy.types.Object"] = []
    try:
        # Load reference objects with a mapping so Blender assigns unique names if colliding
        with bpy.data.libraries.load(abs_ref, link=False) as (data_from, data_to):
            data_to.objects = list(data_from.objects)
        appended = [o for o in bpy.data.objects if o not in before_objs]
        ref_objs = appended

        # Map Blender-renamed appended object names back to their original names
        cur_by_name = {o.name: o for o in current_meshes}
        ref_meshes_by_orig_name: Dict[str, "bpy.types.Object"] = {}
        for o in ref_objs:
            if o.type != "MESH" or _is_helper_mesh(o):
                continue
            orig_name = re.sub(r"\.\d{3}$", "", o.name) if o.name not in cur_by_name else o.name
            if o.name in cur_by_name and orig_name != o.name:
                ref_meshes_by_orig_name[o.name] = o
            else:
                ref_meshes_by_orig_name[orig_name] = o

        cur_names = set(cur_by_name.keys())
        ref_names = set(ref_meshes_by_orig_name.keys())

        missing_in_cur = sorted(ref_names - cur_names)
        extra_in_cur = sorted(cur_names - ref_names)
        if missing_in_cur:
            report["vertexCountMatch"] = False
            report["topologyMatch"] = False
            report["mismatches"].append(f"Missing mesh(es) vs reference: {', '.join(missing_in_cur)}")
        if extra_in_cur:
            report["vertexCountMatch"] = False
            report["topologyMatch"] = False
            report["mismatches"].append(f"Extra mesh(es) vs reference: {', '.join(extra_in_cur)}")

        max_delta = 0.0
        for name in sorted(cur_names & ref_names):
            cur = cur_by_name[name]
            ref = ref_meshes_by_orig_name[name]
            cm, rm = cur.data, ref.data

            if len(cm.vertices) != len(rm.vertices):
                report["vertexCountMatch"] = False
                report["topologyMatch"] = False
                report["mismatches"].append(
                    f"Mesh '{name}' vertex count mismatch: cur={len(cm.vertices)} vs ref={len(rm.vertices)}"
                )
            else:
                for cv, rv in zip(cm.vertices, rm.vertices):
                    d = (cv.co - rv.co).length
                    if d > max_delta:
                        max_delta = d
                if max_delta > tolerance:
                    report["vertexCountMatch"] = False

            if len(cm.polygons) != len(rm.polygons):
                report["topologyMatch"] = False
                report["mismatches"].append(
                    f"Mesh '{name}' face count mismatch: cur={len(cm.polygons)} vs ref={len(rm.polygons)}"
                )
            else:
                for cp, rp in zip(cm.polygons, rm.polygons):
                    if tuple(cp.vertices) != tuple(rp.vertices):
                        report["topologyMatch"] = False
                        report["mismatches"].append(f"Mesh '{name}' polygon topology mismatch")
                        break

            # UV parity
            c_uvs = [uv.name for uv in cm.uv_layers]
            r_uvs = [uv.name for uv in rm.uv_layers]
            if c_uvs != r_uvs:
                report["uvMatch"] = False
                report["mismatches"].append(f"Mesh '{name}' UV layers mismatch: cur={c_uvs} vs ref={r_uvs}")
            else:
                for uv_name in c_uvs:
                    cu = cm.uv_layers[uv_name].data
                    ru = rm.uv_layers[uv_name].data
                    if len(cu) != len(ru):
                        report["uvMatch"] = False
                        report["mismatches"].append(f"Mesh '{name}' UV loop count mismatch on '{uv_name}'")
                        break
                    uv_max = 0.0
                    for a, b in zip(cu, ru):
                        d = (a.uv - b.uv).length
                        if d > uv_max:
                            uv_max = d
                            if uv_max > tolerance:
                                break
                    if uv_max > tolerance:
                        report["uvMatch"] = False
                        report["mismatches"].append(
                            f"Mesh '{name}' UV coords diverged on '{uv_name}' (delta={uv_max:.6f})"
                        )
                        break

            # Weight parity
            c_vgs = [vg.name for vg in cur.vertex_groups]
            r_vgs = [vg.name for vg in ref.vertex_groups]
            if set(c_vgs) != set(r_vgs):
                report["weightMatch"] = False
                report["mismatches"].append(f"Mesh '{name}' vertex group names mismatch")
            elif len(cm.vertices) == len(rm.vertices):
                c_idx_name = {vg.index: vg.name for vg in cur.vertex_groups}
                r_idx_name = {vg.index: vg.name for vg in ref.vertex_groups}
                for cv, rv in zip(cm.vertices, rm.vertices):
                    cw = {c_idx_name[g.group]: g.weight for g in cv.groups if g.group in c_idx_name}
                    rw = {r_idx_name[g.group]: g.weight for g in rv.groups if g.group in r_idx_name}
                    keys = set(cw.keys()) | set(rw.keys())
                    if any(abs(cw.get(k, 0.0) - rw.get(k, 0.0)) > tolerance for k in keys):
                        report["weightMatch"] = False
                        report["mismatches"].append(f"Mesh '{name}' vertex weight mismatch at vertex {cv.index}")
                        break

            # Shape key parity
            c_sk = getattr(cm, "shape_keys", None)
            r_sk = getattr(rm, "shape_keys", None)
            c_knames = [kb.name for kb in c_sk.key_blocks] if c_sk else []
            r_knames = [kb.name for kb in r_sk.key_blocks] if r_sk else []
            if c_knames != r_knames:
                report["shapeKeyMatch"] = False
                report["mismatches"].append(f"Mesh '{name}' shape key names mismatch")
            elif c_sk and r_sk:
                for ck, rk in zip(c_sk.key_blocks, r_sk.key_blocks):
                    if len(ck.data) != len(rk.data):
                        report["shapeKeyMatch"] = False
                        report["mismatches"].append(f"Mesh '{name}' shape key '{ck.name}' length mismatch")
                        break
                    sk_max = 0.0
                    for cp, rp in zip(ck.data, rk.data):
                        d = (cp.co - rp.co).length
                        if d > sk_max:
                            sk_max = d
                            if sk_max > tolerance:
                                break
                    if sk_max > tolerance:
                        report["shapeKeyMatch"] = False
                        report["mismatches"].append(
                            f"Mesh '{name}' shape key '{ck.name}' diverged (delta={sk_max:.6f})"
                        )
                        break

            # Driver parity
            c_drvs = _collect_owner_driver_signatures(cur)
            r_drvs = _collect_owner_driver_signatures(ref)
            if c_drvs != r_drvs:
                report["driverMatch"] = False
                report["mismatches"].append(
                    f"Mesh '{name}' driver parity mismatch: cur={len(c_drvs)} vs ref={len(r_drvs)}"
                )

        report["maxVertexDelta"] = round(max_delta, 8)
        if max_delta > tolerance:
            report["mismatches"].append(
                f"Max vertex delta {max_delta:.6g} exceeds tolerance {tolerance:.6g}"
            )
    finally:
        for o in list(bpy.data.objects):
            if o not in before_objs:
                try:
                    bpy.data.objects.remove(o, do_unlink=True)
                except Exception:
                    pass
        for m in list(bpy.data.meshes):
            if m not in before_meshes and m.users == 0:
                try:
                    bpy.data.meshes.remove(m)
                except Exception:
                    pass
        for a in list(bpy.data.armatures):
            if a not in before_armatures and a.users == 0:
                try:
                    bpy.data.armatures.remove(a)
                except Exception:
                    pass
        for mat in list(bpy.data.materials):
            if mat not in before_mats and mat.users == 0:
                try:
                    bpy.data.materials.remove(mat)
                except Exception:
                    pass
        for img in list(bpy.data.images):
            if img not in before_imgs and img.users == 0:
                try:
                    bpy.data.images.remove(img)
                except Exception:
                    pass

    return report


def _cmd_verify(args: argparse.Namespace) -> int:
    try:
        recipe = load_recipe_config(args.recipe_json) if args.recipe_json else None
    except Exception as exc:
        print("MV_ASSEMBLY_RESULT:" + json.dumps({
            "ok": False,
            "passed": False,
            "errorCode": "INVALID_RECIPE",
            "error": f"Failed to load verify recipe: {exc}",
        }, ensure_ascii=False), flush=True)
        return 2

    verify_cfg = recipe["verify"] if recipe else {
        "checkDrivers": True,
        "checkShapeKeys": True,
        "poseTestBones": [],
        "referenceBlendPath": None,
        "maxVertexDelta": None,
    }
    check_drivers = bool(verify_cfg["checkDrivers"]) and not bool(args.no_check_drivers)
    check_shape_keys = bool(verify_cfg["checkShapeKeys"]) and not bool(args.no_check_shape_keys)

    cli_pose_bones = [s.strip() for s in (args.pose_bones or "").split(",") if s.strip()]
    pose_test_bones = cli_pose_bones or list(verify_cfg["poseTestBones"])

    ref_blend = args.reference_blend or verify_cfg["referenceBlendPath"]
    tolerance = (
        float(args.max_vertex_delta)
        if args.max_vertex_delta is not None
        else (float(verify_cfg["maxVertexDelta"]) if verify_cfg["maxVertexDelta"] is not None else 1e-4)
    )

    scene = bpy.context.scene
    col_map = _build_collection_map(scene)

    expected = [s.strip() for s in (args.expect_objects or "").split(",") if s.strip()]
    by_name = {o.name: o for o in bpy.data.objects}

    errors: List[str] = []
    warnings: List[str] = []

    missing_objects = [name for name in expected if name not in by_name]
    if missing_objects:
        errors.append(f"Expected object(s) missing on re-open: {', '.join(missing_objects)}")

    non_helper_meshes = [
        o for o in bpy.data.objects if o.type == "MESH" and not _is_helper_mesh(o, col_map.get(o.name, []))
    ]
    if not non_helper_meshes:
        errors.append("No valid non-helper mesh objects found on re-open")

    armatures = [o for o in bpy.data.objects if o.type == "ARMATURE" and o.data is not None]
    total_bones = sum(len(a.data.bones) for a in armatures)

    object_reports: List[Dict[str, Any]] = []
    mesh_stats: List[Dict[str, Any]] = []
    armature_bindings: Dict[str, Optional[str]] = {}
    shape_key_counts: Dict[str, int] = {}

    total_vertices = 0
    total_faces = 0
    total_shape_keys = 0
    total_uv_layers = 0
    total_vertex_groups = 0

    for obj in non_helper_meshes:
        mesh = obj.data
        v_count = len(mesh.vertices) if mesh is not None else 0
        f_count = len(mesh.polygons) if mesh is not None else 0
        if v_count == 0 or f_count == 0:
            errors.append(f"Mesh '{obj.name}' has empty geometry (v={v_count}, f={f_count})")

        sk = getattr(mesh, "shape_keys", None) if mesh is not None else None
        sk_count = len(sk.key_blocks) if sk is not None else 0
        shape_key_counts[obj.name] = sk_count

        uv_layers = [uv.name for uv in getattr(mesh, "uv_layers", ())] if mesh is not None else []
        vg_names = [vg.name for vg in obj.vertex_groups]

        arm_obj = _find_armature_obj(obj)
        arm_name = arm_obj.name if arm_obj is not None else None
        armature_bindings[obj.name] = arm_name

        arm_bone_set = {b.name for b in arm_obj.data.bones} if (arm_obj is not None and arm_obj.data is not None) else set()
        unmatched_vgs = [vg for vg in vg_names if vg not in arm_bone_set] if arm_obj is not None else []

        for mod in obj.modifiers:
            if mod.type == "ARMATURE" and getattr(mod, "object", None) is None:
                errors.append(f"Mesh '{obj.name}' has dangling Armature modifier '{mod.name}' (object=None)")

        empty_mat_slots = sum(1 for slot in obj.material_slots if slot.material is None)
        if empty_mat_slots > 0:
            warnings.append(f"Mesh '{obj.name}' has {empty_mat_slots} empty material slot(s)")

        total_vertices += v_count
        total_faces += f_count
        total_shape_keys += sk_count
        total_uv_layers += len(uv_layers)
        total_vertex_groups += len(vg_names)

        stat_entry = {
            "objectName": obj.name,
            "vertexCount": v_count,
            "faceCount": f_count,
            "uvLayerCount": len(uv_layers),
            "uvLayers": uv_layers,
            "vertexGroupCount": len(vg_names),
            "unmatchedVertexGroups": unmatched_vgs[:64],
            "shapeKeyCount": sk_count,
            "materialCount": len(obj.material_slots),
            "armatureName": arm_name,
        }
        mesh_stats.append(stat_entry)
        object_reports.append(
            {
                "objectName": obj.name,
                "vertexCount": v_count,
                "faceCount": f_count,
                "materialCount": len(obj.material_slots),
                "shapeKeyCount": sk_count,
                "vertexGroupCount": len(vg_names),
                "armatureName": arm_name,
            }
        )

    # Check images & external libraries
    missing_images: List[str] = []
    packed_images = 0
    for img in bpy.data.images:
        if img.name in ("Render Result", "Viewer Node"):
            continue
        if img.packed_file is not None:
            packed_images += 1
            continue
        if not img.filepath:
            continue
        abs_fp = bpy.path.abspath(img.filepath)
        if not abs_fp or not os.path.isfile(abs_fp):
            missing_images.append(img.filepath or img.name)

    missing_libraries: List[str] = []
    for lib in bpy.data.libraries:
        abs_lib = bpy.path.abspath(lib.filepath) if lib.filepath else ""
        if not abs_lib or not os.path.isfile(abs_lib):
            missing_libraries.append(lib.filepath or lib.name)

    if missing_images:
        warnings.append(f"{len(missing_images)} image link(s) are missing on disk")
    if missing_libraries:
        errors.append(f"{len(missing_libraries)} external library link(s) are missing on disk")

    # Audit drivers
    drivers_checked = 0
    broken_drivers: List[Dict[str, str]] = []
    if check_drivers:
        drivers_checked, broken_drivers = _audit_all_drivers(warnings=warnings)
        if broken_drivers:
            errors.append(f"{len(broken_drivers)} broken driver(s) detected")

    # Audit shape keys
    shape_key_errors: List[Dict[str, str]] = []
    if check_shape_keys:
        shape_key_errors = _audit_shape_keys(non_helper_meshes)
        if shape_key_errors:
            errors.append(f"{len(shape_key_errors)} shape key error(s) detected")

    # Rest-pose depsgraph evaluation sanity
    rest_nan, rest_bounds, rest_radius = _evaluate_meshes_sanity(non_helper_meshes)
    if rest_nan > 0:
        errors.append(f"Rest-pose evaluation produced {rest_nan} NaN/Inf vertices")

    # Multi-bone pose deformation sanity test (in-memory only, never saved)
    pose_checks: List[Dict[str, Any]] = []
    pose_sanity_passed = True
    tested_pose_bone: Optional[str] = None
    posed_bounds: Optional[Dict[str, List[float]]] = None
    posed_nan = 0
    should_pose_check = bool(args.pose_check) or bool(pose_test_bones)

    if should_pose_check:
        primary_arm = _pick_primary_armature(list(bpy.data.objects))
        if primary_arm is not None:
            bones_to_test = _discover_pose_test_bones(primary_arm, pose_test_bones)
            if not bones_to_test:
                warnings.append("Armature has no pose bones for pose sanity check")
            for bname in bones_to_test:
                pbone = primary_arm.pose.bones.get(bname) if primary_arm.pose else None
                if pbone is None:
                    pose_sanity_passed = False
                    pose_checks.append(
                        {
                            "boneName": bname,
                            "angleDeg": 15.0,
                            "passed": False,
                            "nanVertices": 0,
                            "restRadius": round(rest_radius, 5),
                            "posedRadius": round(rest_radius, 5),
                            "error": "bone_not_found",
                        }
                    )
                    errors.append(f"Pose test bone '{bname}' not found on armature '{primary_arm.name}'")
                    continue
                if tested_pose_bone is None:
                    tested_pose_bone = pbone.name
                orig_mode = pbone.rotation_mode
                orig_euler = pbone.rotation_euler.copy()
                orig_quat = pbone.rotation_quaternion.copy()
                bone_passed = True
                bone_err: Optional[str] = None
                b_nan = 0
                b_radius = rest_radius
                try:
                    pbone.rotation_mode = "XYZ"
                    pbone.rotation_euler = Euler((math.radians(15.0), 0.0, 0.0), "XYZ")
                    b_nan, b_bounds, b_radius = _evaluate_meshes_sanity(non_helper_meshes)
                    posed_nan += b_nan
                    if posed_bounds is None:
                        posed_bounds = b_bounds
                    if b_nan > 0:
                        bone_passed = False
                        pose_sanity_passed = False
                        bone_err = f"produced {b_nan} NaN/Inf vertices"
                        errors.append(f"Pose sanity check on '{bname}' {bone_err}")
                    if rest_radius > 0.0 and b_radius > rest_radius * 5.0:
                        bone_passed = False
                        pose_sanity_passed = False
                        bone_err = f"exploded bounds (rest_r={rest_radius:.3f}, posed_r={b_radius:.3f})"
                        errors.append(f"Pose sanity check on '{bname}' detected {bone_err}")
                except Exception as exc:
                    bone_passed = False
                    pose_sanity_passed = False
                    bone_err = str(exc)
                    errors.append(f"Pose sanity check on '{bname}' failed: {exc}")
                finally:
                    pbone.rotation_mode = orig_mode
                    pbone.rotation_euler = orig_euler
                    pbone.rotation_quaternion = orig_quat
                    bpy.context.evaluated_depsgraph_get().update()

                pc_entry: Dict[str, Any] = {
                    "boneName": bname,
                    "angleDeg": 15.0,
                    "passed": bone_passed,
                    "nanVertices": b_nan,
                    "restRadius": round(rest_radius, 5),
                    "posedRadius": round(b_radius, 5),
                }
                if bone_err:
                    pc_entry["error"] = bone_err
                pose_checks.append(pc_entry)
        else:
            warnings.append("No armature present for pose sanity check")

    # Optional reference .blend parity comparison
    reference_parity: Optional[Dict[str, Any]] = None
    if ref_blend:
        reference_parity = _compare_with_reference_blend(ref_blend, non_helper_meshes, tolerance=tolerance)
        if reference_parity["mismatches"]:
            errors.append(
                f"Reference parity check failed with {len(reference_parity['mismatches'])} mismatch(es)"
            )

    # Optional postVerify hook
    hook_results: List[Dict[str, Any]] = []
    if recipe and recipe["hooks"].get("postVerify"):
        try:
            h_res = _run_hook(
                "postVerify",
                recipe["hooks"]["postVerify"],
                args.hooks_dir,
                {
                    "stage": "postVerify",
                    "bpy": bpy,
                    "blendPath": bpy.data.filepath,
                    "meshStats": mesh_stats,
                    "driversChecked": drivers_checked,
                    "brokenDrivers": broken_drivers,
                    "shapeKeyErrors": shape_key_errors,
                    "poseChecks": pose_checks,
                    "referenceParity": reference_parity,
                    "recipe": recipe["raw"],
                    "warnings": warnings,
                },
                warnings,
            )
            hook_results.append(h_res)
            if not h_res.get("ok"):
                errors.append(h_res.get("error") or "postVerify hook returned ok=False")
        except Exception as exc:
            errors.append(f"postVerify hook failed: {exc}")

    if args.strict_images and missing_images:
        errors.append("Strict image verification failed due to missing image files")

    passed = (
        len(errors) == 0
        and len(broken_drivers) == 0
        and len(shape_key_errors) == 0
        and all(pc["passed"] for pc in pose_checks)
        and (reference_parity is None or len(reference_parity["mismatches"]) == 0)
        and (not args.strict_images or len(missing_images) == 0)
    )

    summary = {
        "meshCount": len(non_helper_meshes),
        "armatureCount": len(armatures),
        "totalVertices": total_vertices,
        "totalFaces": total_faces,
        "totalShapeKeys": total_shape_keys,
        "totalBones": total_bones,
        "totalUvLayers": total_uv_layers,
        "totalVertexGroups": total_vertex_groups,
    }

    payload = {
        "ok": True,
        "mode": "verify",
        "passed": passed,
        "schemaVersion": 1,
        "engine": "blender-consistency-v1",
        "blenderVersion": bpy.app.version_string,
        "blendPath": bpy.data.filepath,
        "summary": summary,
        "meshStats": mesh_stats,
        "meshes": mesh_stats,
        "driversChecked": drivers_checked,
        "brokenDrivers": broken_drivers,
        "shapeKeyErrors": shape_key_errors,
        "poseChecks": pose_checks,
        "referenceParity": reference_parity,
        "hookResults": hook_results,
        # Legacy fields preserved for backward compatibility
        "verifiedMeshCount": len(non_helper_meshes),
        "armatureCount": len(armatures),
        "expectedObjects": expected,
        "missingObjects": missing_objects,
        "packedImageCount": packed_images,
        "missingImages": sorted(set(missing_images)),
        "missingLibraries": sorted(set(missing_libraries)),
        "nanVertexCount": rest_nan + posed_nan,
        "restBounds": rest_bounds,
        "poseSanityChecked": should_pose_check,
        "poseSanityPassed": pose_sanity_passed,
        "testedPoseBone": tested_pose_bone,
        "posedBounds": posed_bounds,
        "shapeKeyCounts": shape_key_counts,
        "armatureBindings": armature_bindings,
        "objects": object_reports,
        "warnings": warnings,
        "errors": errors,
    }
    print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
    return 0 if passed else 3


def _parse_args(argv: Sequence[str]) -> argparse.Namespace:
    script_args = list(argv[argv.index("--") + 1 :]) if "--" in argv else []
    parser = argparse.ArgumentParser(description="Blender L2 extract, L3 assemble & Pass-2 verify")
    sub = parser.add_subparsers(dest="subcommand", required=True)

    p_ext = sub.add_parser("extract")
    p_ext.add_argument("--out", required=True)
    p_ext.add_argument("--objects", required=True, help="Comma-separated object names to extract")
    p_ext.add_argument("--no-armature", action="store_true")
    p_ext.add_argument("--no-pack-images", action="store_true")

    p_asm = sub.add_parser("assemble")
    p_asm.add_argument("--out", required=True)
    p_asm.add_argument("--part", dest="parts", action="append", default=[], required=True)
    p_asm.add_argument("--hide-base-objects", default=None)
    p_asm.add_argument("--recipe-json", dest="recipe_json", default=None)
    p_asm.add_argument("--hooks-dir", dest="hooks_dir", default=None)
    p_asm.add_argument(
        "--armature-merge-policy",
        dest="armature_merge_policy",
        choices=sorted(VALID_ARMATURE_MERGE_POLICIES),
        default=None,
    )
    p_asm.add_argument("--preserve-physics-helpers", dest="preserve_physics_helpers", action="store_true")
    p_asm.add_argument("--no-pack-images", action="store_true")

    p_ver = sub.add_parser("verify")
    p_ver.add_argument("--expect-objects", default="")
    p_ver.add_argument("--pose-check", action="store_true")
    p_ver.add_argument("--pose-bones", dest="pose_bones", default="")
    p_ver.add_argument("--recipe-json", dest="recipe_json", default=None)
    p_ver.add_argument("--hooks-dir", dest="hooks_dir", default=None)
    p_ver.add_argument("--reference-blend", dest="reference_blend", default=None)
    p_ver.add_argument("--max-vertex-delta", dest="max_vertex_delta", type=float, default=None)
    p_ver.add_argument("--no-check-drivers", dest="no_check_drivers", action="store_true")
    p_ver.add_argument("--no-check-shape-keys", dest="no_check_shape_keys", action="store_true")
    p_ver.add_argument("--strict-images", action="store_true")

    return parser.parse_args(script_args)


def main() -> int:
    if bpy is None:
        raise RuntimeError("blender_assemble_script.main() must be executed inside Blender")
    args = _parse_args(sys.argv)
    if args.subcommand == "extract":
        return _cmd_extract(args)
    if args.subcommand == "assemble":
        return _cmd_assemble(args)
    if args.subcommand == "verify":
        return _cmd_verify(args)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
