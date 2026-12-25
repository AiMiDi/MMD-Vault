"""Blender-embedded L2 Part Extractor, L3 Assembler & Pass-2 Re-Open Verifier (M7/M8).

Executed inside Blender background mode with strict safety flags:
    blender -b <file.blend> --factory-startup --disable-autoexec --python blender_assemble_script.py -- <subcommand> ...

Subcommands:
  - extract: isolate specified object(s) + armature + dependencies into a new standalone `.blend` at `--out`.
  - assemble: combine base `.blend` + one or more `--part` `.blend` files into a new `.blend` at `--out`.
  - verify: read-only re-open verification of geometry, shape keys, materials, images/libs, armature bindings, and pose sanity.

NEVER mutates or overwrites any input `.blend` file. Emits `MV_ASSEMBLY_RESULT:<json>` to stdout.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import sys
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

import bpy  # type: ignore
from mathutils import Euler, Vector  # type: ignore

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

# Preferred candidate bones for pose sanity check (MMD JP + English standard names)
POSE_TEST_BONE_CANDIDATES = (
    "上半身",
    "上半身2",
    "腰",
    "右腕",
    "左腕",
    "首",
    "spine",
    "chest",
    "upper_body",
    "upperbody",
    "arm.l",
    "arm.r",
    "upper_arm.l",
    "upper_arm.r",
    "neck",
)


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
                # Fallback to absolute path if pack fails on unusual format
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


_DRIVER_SOURCE = "_mv_driver_source_v1"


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
            # A bare body may lack outfit-only controls (e.g. hide shirt).
            # Retain these sliders without adding geometry to the base.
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
    # Blender may rename appended objects. Keep the exact pre-append identity
    # only for implicit controller meshes, never for explicitly requested parts.
    for obj in keep_objs:
        if _DRIVER_SOURCE in obj:
            del obj[_DRIVER_SOURCE]
    for source, _ in _mesh_driver_inputs(keep_objs):
        if source in keep_objs and source not in roots:
            source[_DRIVER_SOURCE] = source.name

    # Preserve world transform for any kept object whose parent is NOT kept
    saved_world: Dict[str, Any] = {}
    for obj in keep_objs:
        if obj.parent is not None and obj.parent not in keep_objs:
            saved_world[obj.name] = obj.matrix_world.copy()
            obj.parent = None
            obj.matrix_world = saved_world[obj.name]

    _remember_key_sources(keep_objs)
    # Remove all non-kept objects (in memory only)
    for obj in list(bpy.data.objects):
        if obj not in keep_objs:
            bpy.data.objects.remove(obj, do_unlink=True)

    scene = bpy.context.scene
    _cleanup_empty_collections(scene.collection)

    # Ensure every kept object is linked into the active scene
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

    scene = bpy.context.scene
    base_col_map = _build_collection_map(scene)
    base_armature = _pick_primary_armature(list(bpy.data.objects))
    base_bones: Set[str] = (
        {b.name for b in base_armature.data.bones}
        if base_armature is not None and base_armature.data is not None
        else set()
    )

    # Optionally hide base meshes being replaced (e.g. swapping hair or outfit)
    hidden_base: List[str] = []
    if args.hide_base_objects:
        to_hide = {s.strip() for s in args.hide_base_objects.split(",") if s.strip()}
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

    assembled_col = bpy.data.collections.get("MV_AssembledParts")
    if assembled_col is None:
        assembled_col = bpy.data.collections.new("MV_AssembledParts")
        scene.collection.children.link(assembled_col)

    assembled_parts_report: List[Dict[str, Any]] = []
    assembled_mesh_names: List[str] = []
    warnings: List[str] = []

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
        # A driver dependency must not become a second visible copy of the body.
        # Match against the original base only, never another appended part.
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
        discarded_helpers: List["bpy.types.Object"] = []

        for obj in appended_objs:
            if obj.type == "ARMATURE":
                appended_armatures.append(obj)
            elif obj.type == "MESH" and not _is_helper_mesh(obj):
                kept_part_meshes.append(obj)
            else:
                discarded_helpers.append(obj)

        part_mesh_entries: List[Dict[str, Any]] = []
        rebound_rigs = set()
        used_appended_armatures: Set["bpy.types.Object"] = set()

        # library.load does not evaluate world matrices. Link the hierarchy
        # and snapshot all transforms before changing any parents.
        for obj in appended_objs:
            if obj.name not in assembled_col.objects:
                assembled_col.objects.link(obj)
        bpy.context.view_layer.update()
        part_world = {obj: obj.matrix_world.copy() for obj in kept_part_meshes}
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

            if base_armature is not None and (len(matched) > 0 or len(vg_names) == 0 or part_orig_arm is not None):
                # Re-bind mesh to base armature cleanly while preserving world transform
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
                # Independent prop rig with zero bone overlap against base armature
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

        # Cleanly remove duplicate/unused appended armatures and helper objects
        for helper in discarded_helpers:
            try:
                bpy.data.objects.remove(helper, do_unlink=True)
            except Exception:
                pass
        for arm in appended_armatures:
            if arm not in used_appended_armatures:
                # Modifiers were rebound above. Bone transform drivers and
                # constraints also need a live ID before the old rig goes away.
                if arm in rebound_rigs:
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

    # Pack or absolutize external images referenced by all non-helper meshes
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
        "baseArmature": base_armature.name if base_armature else None,
        "baseBoneCount": len(base_bones),
        "baseMeshes": base_meshes,
        "hiddenBaseObjects": hidden_base,
        "assembledMeshes": assembled_mesh_names,
        "parts": assembled_parts_report,
        "packedImageCount": packed_count,
        "missingImages": missing_images,
        "warnings": warnings,
    }
    print("MV_ASSEMBLY_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
    return 0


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


def _pick_pose_test_bone(arm_obj: "bpy.types.Object") -> Optional["bpy.types.PoseBone"]:
    if arm_obj.pose is None or not arm_obj.pose.bones:
        return None
    by_lower = {pb.name.lower(): pb for pb in arm_obj.pose.bones}
    for cand in POSE_TEST_BONE_CANDIDATES:
        if cand in by_lower:
            return by_lower[cand]
    for pb in arm_obj.pose.bones:
        if pb.parent is not None:
            return pb
    return arm_obj.pose.bones[0]


def _cmd_verify(args: argparse.Namespace) -> int:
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

    object_reports: List[Dict[str, Any]] = []
    armature_bindings: Dict[str, Optional[str]] = {}
    shape_key_counts: Dict[str, int] = {}

    for obj in non_helper_meshes:
        mesh = obj.data
        v_count = len(mesh.vertices) if mesh is not None else 0
        f_count = len(mesh.polygons) if mesh is not None else 0
        if v_count == 0 or f_count == 0:
            errors.append(f"Mesh '{obj.name}' has empty geometry (v={v_count}, f={f_count})")

        sk = getattr(mesh, "shape_keys", None) if mesh is not None else None
        sk_count = len(sk.key_blocks) if sk is not None else 0
        shape_key_counts[obj.name] = sk_count

        arm_obj = _find_armature_obj(obj)
        arm_name = arm_obj.name if arm_obj is not None else None
        armature_bindings[obj.name] = arm_name

        # Check for broken Armature modifiers (modifier present with object=None)
        for mod in obj.modifiers:
            if mod.type == "ARMATURE" and getattr(mod, "object", None) is None:
                errors.append(f"Mesh '{obj.name}' has dangling Armature modifier '{mod.name}' (object=None)")

        empty_mat_slots = sum(1 for slot in obj.material_slots if slot.material is None)
        if empty_mat_slots > 0:
            warnings.append(f"Mesh '{obj.name}' has {empty_mat_slots} empty material slot(s)")

        object_reports.append(
            {
                "objectName": obj.name,
                "vertexCount": v_count,
                "faceCount": f_count,
                "materialCount": len(obj.material_slots),
                "shapeKeyCount": sk_count,
                "vertexGroupCount": len(obj.vertex_groups),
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

    # Rest-pose depsgraph evaluation sanity
    rest_nan, rest_bounds, rest_radius = _evaluate_meshes_sanity(non_helper_meshes)
    if rest_nan > 0:
        errors.append(f"Rest-pose evaluation produced {rest_nan} NaN/Inf vertices")

    # Optional pose deformation sanity test (in-memory only, never saved)
    pose_sanity_passed = True
    tested_pose_bone: Optional[str] = None
    posed_bounds: Optional[Dict[str, List[float]]] = None
    posed_nan = 0

    if args.pose_check:
        primary_arm = _pick_primary_armature(list(bpy.data.objects))
        if primary_arm is not None:
            pbone = _pick_pose_test_bone(primary_arm)
            if pbone is not None:
                tested_pose_bone = pbone.name
                orig_mode = pbone.rotation_mode
                orig_euler = pbone.rotation_euler.copy()
                orig_quat = pbone.rotation_quaternion.copy()
                try:
                    pbone.rotation_mode = "XYZ"
                    pbone.rotation_euler = Euler((math.radians(15.0), 0.0, 0.0), "XYZ")
                    posed_nan, posed_bounds, posed_radius = _evaluate_meshes_sanity(non_helper_meshes)
                    if posed_nan > 0:
                        pose_sanity_passed = False
                        errors.append(f"Pose sanity check produced {posed_nan} NaN/Inf vertices")
                    if rest_radius > 0.0 and posed_radius > rest_radius * 5.0:
                        pose_sanity_passed = False
                        errors.append(
                            f"Pose sanity check detected exploded mesh bounds (rest_r={rest_radius:.3f}, posed_r={posed_radius:.3f})"
                        )
                finally:
                    pbone.rotation_mode = orig_mode
                    pbone.rotation_euler = orig_euler
                    pbone.rotation_quaternion = orig_quat
            else:
                warnings.append("Armature has no pose bones for pose sanity check")
        else:
            warnings.append("No armature present for pose sanity check")

    passed = len(errors) == 0 and (not args.strict_images or len(missing_images) == 0)
    if args.strict_images and missing_images:
        errors.append("Strict image verification failed due to missing image files")

    payload = {
        "ok": True,
        "mode": "verify",
        "passed": passed,
        "schemaVersion": 1,
        "blenderVersion": bpy.app.version_string,
        "blendPath": bpy.data.filepath,
        "verifiedMeshCount": len(non_helper_meshes),
        "armatureCount": sum(1 for o in bpy.data.objects if o.type == "ARMATURE"),
        "expectedObjects": expected,
        "missingObjects": missing_objects,
        "packedImageCount": packed_images,
        "missingImages": sorted(set(missing_images)),
        "missingLibraries": sorted(set(missing_libraries)),
        "nanVertexCount": rest_nan + posed_nan,
        "restBounds": rest_bounds,
        "poseSanityChecked": bool(args.pose_check),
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
    p_asm.add_argument("--no-pack-images", action="store_true")

    p_ver = sub.add_parser("verify")
    p_ver.add_argument("--expect-objects", default="")
    p_ver.add_argument("--pose-check", action="store_true")
    p_ver.add_argument("--strict-images", action="store_true")

    return parser.parse_args(script_args)


def main() -> int:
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
