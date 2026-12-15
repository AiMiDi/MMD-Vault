"""Blender-embedded display-only GLB preview exporter (M6).

Executed inside Blender background mode with strict safety flags:
    blender -b <file.blend> --factory-startup --disable-autoexec --python blender_glb_script.py -- --out <preview.glb>

NEVER mutates or saves the source `.blend` file. Emits `MV_GLB_RESULT:<json>` to stdout.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

import bpy  # type: ignore
from mathutils import Vector  # type: ignore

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


def _parse_args(argv: Sequence[str]) -> argparse.Namespace:
    script_args = list(argv[argv.index("--") + 1 :]) if "--" in argv else []
    parser = argparse.ArgumentParser(description="Export display-only GLB preview from a .blend file")
    parser.add_argument("--out", required=True, help="Output .glb path")
    parser.add_argument(
        "--objects",
        default=None,
        help="Optional comma-separated mesh object names to export (defaults to all visible character meshes)",
    )
    parser.add_argument(
        "--draco",
        action="store_true",
        help="Enable Draco mesh compression when supported by Blender's glTF exporter",
    )
    parser.add_argument(
        "--no-apply-modifiers",
        action="store_true",
        help="Do not bake modifiers on export",
    )
    return parser.parse_args(script_args)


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


def _is_helper_mesh(obj: "bpy.types.Object", col_paths: Sequence[str]) -> bool:
    if obj.type != "MESH":
        return True
    if getattr(obj, "rigid_body", None) is not None:
        return True
    if getattr(obj, "rigid_body_constraint", None) is not None:
        return True
    mmd_type = _mmd_type_of(obj)
    if mmd_type in ("RIGID_BODY", "JOINT", "ROOT", "TRACK_TARGET"):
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


def _unexclude_layer_collections(layer_col: "bpy.types.LayerCollection", target_names: Set[str]) -> bool:
    """Recursively un-exclude LayerCollections that contain any target object."""
    contains = any(obj.name in target_names for obj in layer_col.collection.objects)
    for child in layer_col.children:
        if _unexclude_layer_collections(child, target_names):
            contains = True
    if contains:
        try:
            layer_col.exclude = False
        except Exception:
            pass
        try:
            layer_col.hide_viewport = False
        except Exception:
            pass
    return contains


def _ensure_selectable(scene: "bpy.types.Scene", targets: Sequence["bpy.types.Object"]) -> None:
    target_names = {obj.name for obj in targets}
    view_layer = bpy.context.view_layer
    _unexclude_layer_collections(view_layer.layer_collection, target_names)

    for obj in targets:
        if obj.name not in view_layer.objects:
            try:
                scene.collection.objects.link(obj)
            except Exception:
                pass
        try:
            obj.hide_viewport = False
        except Exception:
            pass
        try:
            obj.hide_set(False)
        except Exception:
            pass
        try:
            obj.hide_select = False
        except Exception:
            pass

    view_layer.update()


def _world_bbox(objects: Sequence["bpy.types.Object"]) -> Optional[Dict[str, List[float]]]:
    corners: List[Vector] = []
    for obj in objects:
        try:
            for c in obj.bound_box:
                corners.append(obj.matrix_world @ Vector(c))
        except Exception:
            pass
    if not corners:
        return None
    return {
        "min": [round(min(c.x for c in corners), 5), round(min(c.y for c in corners), 5), round(min(c.z for c in corners), 5)],
        "max": [round(max(c.x for c in corners), 5), round(max(c.y for c in corners), 5), round(max(c.z for c in corners), 5)],
    }


def _select_targets(
    scene: "bpy.types.Scene",
    col_map: Dict[str, List[str]],
    requested_names: Optional[List[str]],
) -> Tuple[List["bpy.types.Object"], List["bpy.types.Object"], List[str]]:
    all_meshes = [obj for obj in bpy.data.objects if obj.type == "MESH"]
    helpers = [obj for obj in all_meshes if _is_helper_mesh(obj, col_map.get(obj.name, []))]

    if requested_names:
        by_name = {obj.name: obj for obj in all_meshes}
        selected: List["bpy.types.Object"] = []
        missing: List[str] = []
        for name in requested_names:
            obj = by_name.get(name)
            if obj is None:
                missing.append(name)
            else:
                selected.append(obj)
        return selected, helpers, missing

    non_helpers = [obj for obj in all_meshes if not _is_helper_mesh(obj, col_map.get(obj.name, []))]
    visible_non_helpers = [
        obj for obj in non_helpers if not obj.hide_viewport and not obj.hide_render
    ]
    targets = visible_non_helpers if visible_non_helpers else non_helpers
    return targets, helpers, []


def _gltf_export_kwargs(out_path: str, apply_modifiers: bool, draco: bool) -> Dict[str, Any]:
    try:
        valid_props = set(bpy.ops.export_scene.gltf.get_rna_type().properties.keys())
    except Exception:
        valid_props = set()

    desired: Dict[str, Any] = {
        "filepath": out_path,
        "export_format": "GLB",
        "use_selection": True,
        "export_yup": True,
        "export_apply": apply_modifiers,
        "export_materials": "EXPORT",
        "export_image_format": "AUTO",
        "export_texcoords": True,
        "export_normals": True,
        "export_tangents": False,
        "export_animations": False,
        "export_cameras": False,
        "export_lights": False,
        "export_skins": False,
        "export_morph": False,
        "export_draco_mesh_compression_enable": bool(draco),
    }
    if not valid_props:
        return desired
    return {k: v for k, v in desired.items() if k in valid_props}


def main() -> int:
    args = _parse_args(sys.argv)
    scene = bpy.context.scene
    col_map = _build_collection_map(scene)

    requested_names: Optional[List[str]] = None
    if args.objects:
        requested_names = [s.strip() for s in args.objects.split(",") if s.strip()]

    targets, helpers, missing = _select_targets(scene, col_map, requested_names)
    if missing:
        payload = {
            "ok": False,
            "errorCode": "OBJECTS_NOT_FOUND",
            "error": f"Requested mesh object(s) not found: {', '.join(missing)}",
            "missingObjects": missing,
        }
        print("MV_GLB_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
        return 2

    if not targets:
        payload = {
            "ok": False,
            "errorCode": "NO_EXPORTABLE_MESHES",
            "error": "No exportable character meshes found in .blend file",
        }
        print("MV_GLB_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
        return 2

    # Deselect everything, hide helpers in memory only, select targets
    for obj in bpy.data.objects:
        try:
            obj.select_set(False)
        except Exception:
            pass
    for helper in helpers:
        try:
            helper.hide_viewport = True
            helper.hide_render = True
        except Exception:
            pass

    _ensure_selectable(scene, targets)
    for obj in targets:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = targets[0]

    out_path = os.path.abspath(args.out)
    out_dir = os.path.dirname(out_path)
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)

    apply_mods = not args.no_apply_modifiers
    warnings: List[str] = []
    try:
        kwargs = _gltf_export_kwargs(out_path, apply_modifiers=apply_mods, draco=args.draco)
        bpy.ops.export_scene.gltf(**kwargs)
    except Exception as exc:
        if apply_mods:
            warnings.append(f"export_apply=True failed ({exc}); retried with export_apply=False")
            apply_mods = False
            kwargs = _gltf_export_kwargs(out_path, apply_modifiers=False, draco=args.draco)
            bpy.ops.export_scene.gltf(**kwargs)
        else:
            raise

    vertex_count = sum(len(obj.data.vertices) for obj in targets if obj.data is not None)
    face_count = sum(len(obj.data.polygons) for obj in targets if obj.data is not None)
    file_size = os.path.getsize(out_path) if os.path.isfile(out_path) else 0

    payload = {
        "ok": True,
        "schemaVersion": 1,
        "displayOnly": True,
        "blenderVersion": bpy.app.version_string,
        "blendPath": bpy.data.filepath,
        "outputPath": out_path,
        "fileSize": file_size,
        "meshCount": len(targets),
        "exportedObjects": [obj.name for obj in targets],
        "vertexCount": vertex_count,
        "faceCount": face_count,
        "hiddenHelperCount": len(helpers),
        "appliedModifiers": apply_mods,
        "draco": bool(args.draco),
        "worldBounds": _world_bbox(targets),
        "warnings": warnings,
    }
    print("MV_GLB_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
