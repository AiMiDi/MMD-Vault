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

try:
    import bpy  # type: ignore
    from mathutils import Vector  # type: ignore
except ImportError:  # pragma: no cover - allows importing pure helpers outside Blender
    bpy = None  # type: ignore
    Vector = None  # type: ignore

IMAGE_FORMAT_CHOICES = ("AUTO", "JPEG", "WEBP", "NONE")
DEFAULT_MAX_TEXTURE_SIZE = 1024
DEFAULT_IMAGE_FORMAT = "WEBP"
DEFAULT_IMAGE_QUALITY = 82
DEFAULT_MAX_SUBSURF_LEVEL = 1

PREFERRED_BASE_SOCKET_NAMES = (
    "base tex",
    "base_tex",
    "base color",
    "basecolor",
    "albedo",
    "diffuse color",
    "diffuse",
    "main tex",
    "main_tex",
    "color",
    "tex",
    "main",
    "map",
)

PREFERRED_ALPHA_SOCKET_NAMES = (
    "base alpha",
    "base_alpha",
    "alpha",
    "opacity",
    "mask",
)

EXCLUDED_TEXTURE_KEYWORDS = (
    "toon",
    "sphere",
    "sph",
    "spa",
    "matcap",
    "normal",
    "nrm",
    "bump",
    "rough",
    "metal",
    "spec",
    "ramp",
    "ilm",
    "lightmap",
    "shadow",
    "outline",
    "ao",
    "occlusion",
)

COLOR_WALK_NODE_TYPES = (
    "MIX",
    "MIX_RGB",
    "GAMMA",
    "BRIGHTCONTRAST",
    "HUE_SAT",
    "VALTORGB",
    "RGBTOBW",
    "SEPARATE_COLOR",
    "SEPRGB",
    "EMISSION",
    "BSDF_DIFFUSE",
    "BSDF_TOON",
    "BSDF_GLOSSY",
    "BSDF_TRANSLUCENT",
    "MIX_SHADER",
    "ADD_SHADER",
    "GROUP",
    "REROUTE",
)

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
    parser.add_argument(
        "--max-texture-size",
        type=int,
        default=DEFAULT_MAX_TEXTURE_SIZE,
        help="Max texture dimension in pixels for in-memory downscaling (0 disables)",
    )
    parser.add_argument(
        "--image-format",
        type=lambda s: str(s).strip().upper(),
        choices=IMAGE_FORMAT_CHOICES,
        default=DEFAULT_IMAGE_FORMAT,
        help="Embedded glTF image format (falls back safely if unsupported by Blender RNA)",
    )
    parser.add_argument(
        "--image-quality",
        type=int,
        default=DEFAULT_IMAGE_QUALITY,
        help="Embedded WEBP/JPEG compression quality (1-100)",
    )
    parser.add_argument(
        "--max-subsurf-level",
        type=int,
        default=DEFAULT_MAX_SUBSURF_LEVEL,
        help="Cap SUBSURF modifier levels/render_levels in memory (-1 leaves unchanged)",
    )
    return parser.parse_args(script_args)


def compute_downscale_size(width: int, height: int, max_size: int) -> Optional[Tuple[int, int]]:
    """Compute aspect-ratio-preserving target size, or None when no downscale is needed."""
    if max_size <= 0 or width <= 0 or height <= 0:
        return None
    if max(width, height) <= max_size:
        return None
    if width >= height:
        return max_size, max(1, round(height * (max_size / width)))
    return max(1, round(width * (max_size / height))), max_size


def resolve_image_format(
    requested: str,
    valid_enum_items: Optional[Sequence[str]],
) -> str:
    """Resolve requested glTF image format against Blender RNA enum items with safe fallback."""
    fmt = str(requested or DEFAULT_IMAGE_FORMAT).strip().upper()
    if fmt == "WEBP":
        candidates = ("WEBP", "JPEG", "AUTO")
    elif fmt == "JPEG":
        candidates = ("JPEG", "AUTO")
    elif fmt == "NONE":
        candidates = ("NONE", "AUTO")
    else:
        candidates = ("AUTO",)

    if not valid_enum_items:
        return fmt if fmt in IMAGE_FORMAT_CHOICES else "AUTO"

    valid_set = {str(item).upper() for item in valid_enum_items}
    for cand in candidates:
        if cand in valid_set:
            return cand
    if "AUTO" in valid_set:
        return "AUTO"
    return str(valid_enum_items[0]).upper()


def resolve_gltf_export_kwargs(
    valid_props: Set[str],
    enum_items_by_prop: Dict[str, Sequence[str]],
    out_path: str,
    apply_modifiers: bool,
    draco: bool,
    image_format: str = DEFAULT_IMAGE_FORMAT,
    image_quality: int = DEFAULT_IMAGE_QUALITY,
) -> Tuple[Dict[str, Any], str]:
    """Pure-Python builder for `bpy.ops.export_scene.gltf` kwargs with RNA introspection."""
    resolved_fmt = resolve_image_format(
        image_format,
        enum_items_by_prop.get("export_image_format"),
    )
    quality = max(1, min(100, int(image_quality)))

    desired: Dict[str, Any] = {
        "filepath": out_path,
        "export_format": "GLB",
        "use_selection": True,
        "export_yup": True,
        "export_apply": bool(apply_modifiers),
        "export_materials": "EXPORT",
        "export_image_format": resolved_fmt,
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
        desired["export_image_quality"] = quality
        return desired, resolved_fmt

    if "export_image_quality" in valid_props:
        desired["export_image_quality"] = quality
    if "export_jpeg_quality" in valid_props and (
        resolved_fmt == "JPEG" or "export_image_quality" not in valid_props
    ):
        desired["export_jpeg_quality"] = quality

    filtered = {k: v for k, v in desired.items() if k in valid_props}
    return filtered, resolved_fmt


def _first_linked_from(sock: Any) -> Optional[Tuple[Any, Any]]:
    if sock is None or not getattr(sock, "is_linked", False):
        return None
    links = getattr(sock, "links", None)
    if not links:
        return None
    link = links[0]
    from_node = getattr(link, "from_node", None)
    if from_node is None:
        return None
    return from_node, getattr(link, "from_socket", None)


def _node_key(node: Any) -> Any:
    as_ptr = getattr(node, "as_pointer", None)
    if callable(as_ptr):
        try:
            return ("ptr", as_ptr())
        except Exception:
            pass
    return ("id", id(node))


def _trace_past_reroutes(node: Any, from_socket: Any = None) -> Tuple[Optional[Any], Optional[Any]]:
    cur_node = node
    cur_sock = from_socket
    seen: Set[Any] = set()
    while cur_node is not None and getattr(cur_node, "type", None) == "REROUTE":
        nkey = _node_key(cur_node)
        if nkey in seen:
            return None, None
        seen.add(nkey)
        inputs = getattr(cur_node, "inputs", None) or []
        linked = _first_linked_from(inputs[0]) if inputs else None
        if linked is None:
            return None, None
        cur_node, cur_sock = linked
    return cur_node, cur_sock


def find_active_output_node(nodes: Sequence[Any]) -> Optional[Any]:
    """Return the active `OUTPUT_MATERIAL` node, falling back to the first one found."""
    first_output = None
    for node in nodes:
        if getattr(node, "type", None) == "OUTPUT_MATERIAL":
            if getattr(node, "is_active_output", False):
                return node
            if first_output is None:
                first_output = node
    return first_output


def has_direct_principled_output(output_node: Any) -> bool:
    """True when `output_node.inputs['Surface']` resolves directly (past reroutes) to `BSDF_PRINCIPLED`."""
    if output_node is None:
        return False
    inputs = getattr(output_node, "inputs", None)
    if inputs is None:
        return False
    surface = inputs.get("Surface") if hasattr(inputs, "get") else None
    if surface is None:
        for sock in inputs:
            if getattr(sock, "name", "") == "Surface":
                surface = sock
                break
    linked = _first_linked_from(surface)
    if linked is None:
        return False
    upstream, _ = _trace_past_reroutes(linked[0], linked[1])
    return upstream is not None and getattr(upstream, "type", None) == "BSDF_PRINCIPLED"


def _normalize_rgba(val: Any) -> Optional[Tuple[float, float, float, float]]:
    if val is None or isinstance(val, (str, bytes)):
        return None
    try:
        seq = list(val)
    except TypeError:
        return None
    if len(seq) == 3:
        try:
            return (float(seq[0]), float(seq[1]), float(seq[2]), 1.0)
        except (TypeError, ValueError):
            return None
    if len(seq) >= 4:
        try:
            return (float(seq[0]), float(seq[1]), float(seq[2]), float(seq[3]))
        except (TypeError, ValueError):
            return None
    return None


def _score_base_texture_candidate(
    socket_name: str,
    node: Any,
    image: Any,
) -> int:
    sock_l = (socket_name or "").strip().lower()
    node_label_l = f"{getattr(node, 'name', '')} {getattr(node, 'label', '')}".lower()
    img_name_l = f"{getattr(image, 'name', '')} {getattr(image, 'filepath', '')}".lower()

    if any(kw in sock_l for kw in ("toon", "sphere", "sph", "spa", "normal", "nrm", "bump", "rough", "metal", "spec", "ramp", "ilm", "shadow", "alpha", "opacity", "mask", "ao", "occlusion")):
        return -100

    score = 0
    explicit_base = False
    if sock_l in ("base tex", "base_tex", "base color", "basecolor", "albedo"):
        score += 80
        explicit_base = True
    elif any(kw in sock_l for kw in PREFERRED_BASE_SOCKET_NAMES):
        score += 50
        explicit_base = "base" in sock_l or "albedo" in sock_l or "diffuse" in sock_l

    if not explicit_base:
        if any(kw in node_label_l for kw in EXCLUDED_TEXTURE_KEYWORDS):
            score -= 50
        if any(kw in img_name_l for kw in EXCLUDED_TEXTURE_KEYWORDS):
            score -= 40
    if any(kw in img_name_l for kw in ("base", "albedo", "diffuse", "color", "col", "face", "body", "hair", "cloth")):
        score += 10
    return score


def _find_socket(sockets: Any, names: Sequence[str]) -> Optional[Any]:
    if sockets is None:
        return None
    wanted = {n.lower() for n in names}
    for sock in sockets:
        if str(getattr(sock, "name", "")).strip().lower() in wanted:
            return sock
    return None


def _find_group_output_node(group_tree: Any) -> Optional[Any]:
    if group_tree is None:
        return None
    for node in getattr(group_tree, "nodes", None) or []:
        if getattr(node, "type", None) == "GROUP_OUTPUT":
            return node
    return None


def analyze_material_for_preview(
    node_tree: Any,
    diffuse_color: Any = None,
    use_blend_alpha: bool = False,
) -> Optional[Dict[str, Any]]:
    """Inspect a material node tree for NPR/non-Principled preview conversion.

    Returns None when the material already links a `BSDF_PRINCIPLED` node directly
    to its active `OUTPUT_MATERIAL` Surface input (or has no output node).
    Works on real `bpy.types.NodeTree` objects and lightweight duck-typed test doubles.
    """
    if node_tree is None:
        return None
    nodes = getattr(node_tree, "nodes", None) or []
    output_node = find_active_output_node(nodes)
    if output_node is None:
        return None
    if has_direct_principled_output(output_node):
        return None

    surface = _find_socket(getattr(output_node, "inputs", None), ("Surface",))
    root_linked = _first_linked_from(surface)
    root_node, root_sock = _trace_past_reroutes(*root_linked) if root_linked else (None, None)

    candidates: List[Tuple[int, int, Any, Optional[Any]]] = []
    visited: Set[Any] = set()
    seq_counter = 0

    def walk(node: Any, via_socket_name: str, in_top_level: bool) -> None:
        nonlocal seq_counter
        if node is None:
            return
        nkey = _node_key(node)
        if nkey in visited:
            return
        visited.add(nkey)

        ntype = getattr(node, "type", None)
        if ntype == "TEX_IMAGE":
            img = getattr(node, "image", None)
            if img is not None:
                score = _score_base_texture_candidate(via_socket_name, node, img)
                candidates.append((score, -seq_counter, img, node if in_top_level else None))
                seq_counter += 1
            return

        if ntype not in COLOR_WALK_NODE_TYPES:
            return

        if ntype == "GROUP":
            sub_tree = getattr(node, "node_tree", None)
            if sub_tree is not None:
                g_out = _find_group_output_node(sub_tree)
                if g_out is not None:
                    for inp in getattr(g_out, "inputs", None) or []:
                        linked = _first_linked_from(inp)
                        if linked is not None:
                            u_node, _ = _trace_past_reroutes(linked[0], linked[1])
                            walk(u_node, getattr(inp, "name", via_socket_name), in_top_level=False)

        for inp in getattr(node, "inputs", None) or []:
            inp_name = str(getattr(inp, "name", ""))
            inp_l = inp_name.strip().lower()
            if inp_l in ("alpha", "base alpha", "opacity", "normal", "roughness", "metallic", "fac"):
                continue
            linked = _first_linked_from(inp)
            if linked is not None:
                u_node, _ = _trace_past_reroutes(linked[0], linked[1])
                walk(u_node, inp_name or via_socket_name, in_top_level=in_top_level)

    if root_node is not None:
        walk(root_node, getattr(root_sock, "name", "Surface") if root_sock else "Surface", in_top_level=True)

    # Sort best candidate first (ignore strongly negative utility-only maps unless nothing else exists)
    base_image = None
    base_node = None
    positive_or_neutral = [c for c in candidates if c[0] >= 0]
    if positive_or_neutral:
        positive_or_neutral.sort(key=lambda item: (item[0], item[1]), reverse=True)
        _, _, base_image, base_node = positive_or_neutral[0]

    # Detect alpha source
    alpha_image = None
    alpha_node = None
    alpha_socket_name = "Alpha"
    alpha_value: Optional[float] = None
    alpha_from_base = False

    top_level_keys = {_node_key(n) for n in nodes}

    def inspect_alpha_from_node(node: Any) -> None:
        nonlocal alpha_image, alpha_node, alpha_socket_name, alpha_value
        if node is None:
            return
        ntype = getattr(node, "type", None)
        alpha_sock = _find_socket(getattr(node, "inputs", None), PREFERRED_ALPHA_SOCKET_NAMES)
        if alpha_sock is not None:
            linked = _first_linked_from(alpha_sock)
            if linked is not None:
                u_node, u_sock = _trace_past_reroutes(linked[0], linked[1])
                if u_node is not None and getattr(u_node, "type", None) == "TEX_IMAGE":
                    img = getattr(u_node, "image", None)
                    if img is not None:
                        alpha_image = img
                        alpha_node = u_node if _node_key(u_node) in top_level_keys else None
                        sock_n = str(getattr(u_sock, "name", "Alpha") or "Alpha")
                        alpha_socket_name = sock_n if sock_n in ("Alpha", "Color") else "Alpha"
                        return
            else:
                raw_val = getattr(alpha_sock, "default_value", None)
                if isinstance(raw_val, (int, float)) and float(raw_val) < 0.999:
                    alpha_value = max(0.0, min(1.0, float(raw_val)))
                    return

        if ntype == "MIX_SHADER":
            has_transparent = False
            for inp in getattr(node, "inputs", None) or []:
                linked = _first_linked_from(inp)
                if linked is None:
                    continue
                u_node, _ = _trace_past_reroutes(linked[0], linked[1])
                if u_node is not None and getattr(u_node, "type", None) == "BSDF_TRANSPARENT":
                    has_transparent = True
            if has_transparent:
                fac_sock = _find_socket(getattr(node, "inputs", None), ("Fac",))
                linked = _first_linked_from(fac_sock)
                if linked is not None:
                    u_node, u_sock = _trace_past_reroutes(linked[0], linked[1])
                    if u_node is not None and getattr(u_node, "type", None) == "TEX_IMAGE":
                        img = getattr(u_node, "image", None)
                        if img is not None:
                            alpha_image = img
                            alpha_node = u_node if _node_key(u_node) in top_level_keys else None
                            sock_n = str(getattr(u_sock, "name", "Alpha") or "Alpha")
                            alpha_socket_name = sock_n if sock_n in ("Alpha", "Color") else "Alpha"

    if root_node is not None:
        inspect_alpha_from_node(root_node)

    if alpha_image is None and alpha_value is None and use_blend_alpha and base_image is not None:
        alpha_from_base = True

    # Fallback base RGBA color
    base_color = None
    if root_node is not None:
        col_sock = _find_socket(
            getattr(root_node, "inputs", None),
            ("Diffuse Color", "Base Color", "Color"),
        )
        if col_sock is not None:
            base_color = _normalize_rgba(getattr(col_sock, "default_value", None))
    if base_color is None:
        base_color = _normalize_rgba(diffuse_color)

    return {
        "needsConversion": True,
        "outputNode": output_node,
        "baseImage": base_image,
        "baseNode": base_node,
        "alphaImage": alpha_image,
        "alphaNode": alpha_node,
        "alphaSocketName": alpha_socket_name,
        "alphaFromBase": alpha_from_base,
        "alphaValue": alpha_value,
        "baseColor": base_color,
    }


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


def _cap_subsurf_modifiers(targets: Sequence["bpy.types.Object"], max_level: int) -> int:
    """Cap SUBSURF levels and render_levels in memory only."""
    if max_level < 0:
        return 0
    capped = 0
    for obj in targets:
        for mod in getattr(obj, "modifiers", None) or []:
            if getattr(mod, "type", None) != "SUBSURF":
                continue
            changed = False
            if getattr(mod, "levels", 0) > max_level:
                mod.levels = max_level
                changed = True
            if getattr(mod, "render_levels", 0) > max_level:
                mod.render_levels = max_level
                changed = True
            if changed:
                capped += 1
    return capped


def _collect_target_materials(targets: Sequence["bpy.types.Object"]) -> List["bpy.types.Material"]:
    seen: Set[str] = set()
    materials: List["bpy.types.Material"] = []
    for obj in targets:
        for slot in getattr(obj, "material_slots", None) or []:
            mat = getattr(slot, "material", None)
            if mat is None or mat.name in seen:
                continue
            seen.add(mat.name)
            materials.append(mat)
    return materials


def _wire_display_principled_materials(
    materials: Sequence["bpy.types.Material"],
    warnings: List[str],
) -> int:
    """In memory only, attach a display-only Principled BSDF for NPR/mmd_shader materials."""
    converted = 0
    for mat in materials:
        try:
            if not getattr(mat, "use_nodes", False) or getattr(mat, "node_tree", None) is None:
                continue
            blend_method = getattr(mat, "blend_method", None)
            render_method = getattr(mat, "surface_render_method", None)
            use_blend_alpha = (blend_method in ("CLIP", "HASHED", "BLEND")) or (
                render_method == "BLENDED"
            )
            plan = analyze_material_for_preview(
                mat.node_tree,
                diffuse_color=getattr(mat, "diffuse_color", None),
                use_blend_alpha=use_blend_alpha,
            )
            if plan is None:
                continue

            nt = mat.node_tree
            nodes = nt.nodes
            links = nt.links
            out_node = plan["outputNode"]
            bsdf = nodes.new("ShaderNodeBsdfPrincipled")
            bsdf.label = "MV_Preview_Principled"
            bsdf.location = (out_node.location.x - 320, out_node.location.y)

            if "Roughness" in bsdf.inputs:
                bsdf.inputs["Roughness"].default_value = 0.85
            if "Metallic" in bsdf.inputs:
                bsdf.inputs["Metallic"].default_value = 0.0
            if "Specular IOR Level" in bsdf.inputs:
                bsdf.inputs["Specular IOR Level"].default_value = 0.15
            elif "Specular" in bsdf.inputs:
                bsdf.inputs["Specular"].default_value = 0.15

            base_tex_node = None
            if plan["baseImage"] is not None:
                base_tex_node = plan["baseNode"]
                if base_tex_node is None:
                    base_tex_node = nodes.new("ShaderNodeTexImage")
                    base_tex_node.label = "MV_Preview_BaseTex"
                    base_tex_node.image = plan["baseImage"]
                    base_tex_node.location = (bsdf.location.x - 320, bsdf.location.y)
                if "Color" in base_tex_node.outputs and "Base Color" in bsdf.inputs:
                    links.new(base_tex_node.outputs["Color"], bsdf.inputs["Base Color"])
            elif plan["baseColor"] is not None and "Base Color" in bsdf.inputs:
                bsdf.inputs["Base Color"].default_value = plan["baseColor"]

            alpha_img = plan["alphaImage"]
            if alpha_img is not None and "Alpha" in bsdf.inputs:
                alpha_tex_node = plan["alphaNode"]
                if alpha_tex_node is None:
                    if base_tex_node is not None and base_tex_node.image == alpha_img:
                        alpha_tex_node = base_tex_node
                    else:
                        alpha_tex_node = nodes.new("ShaderNodeTexImage")
                        alpha_tex_node.label = "MV_Preview_AlphaTex"
                        alpha_tex_node.image = alpha_img
                        alpha_tex_node.location = (bsdf.location.x - 320, bsdf.location.y - 280)
                sock_name = plan["alphaSocketName"]
                if sock_name not in alpha_tex_node.outputs:
                    sock_name = "Alpha"
                if sock_name in alpha_tex_node.outputs:
                    links.new(alpha_tex_node.outputs[sock_name], bsdf.inputs["Alpha"])
            elif plan["alphaFromBase"] and base_tex_node is not None and "Alpha" in bsdf.inputs:
                if "Alpha" in base_tex_node.outputs:
                    links.new(base_tex_node.outputs["Alpha"], bsdf.inputs["Alpha"])
            elif plan["alphaValue"] is not None and "Alpha" in bsdf.inputs:
                bsdf.inputs["Alpha"].default_value = plan["alphaValue"]

            if "BSDF" in bsdf.outputs and "Surface" in out_node.inputs:
                links.new(bsdf.outputs["BSDF"], out_node.inputs["Surface"])
                converted += 1
        except Exception as exc:
            warnings.append(f"Material '{mat.name}' preview conversion skipped: {exc}")
    return converted


def _collect_material_images(materials: Sequence["bpy.types.Material"]) -> List["bpy.types.Image"]:
    seen_trees: Set[Any] = set()
    seen_images: Set[str] = set()
    images: List["bpy.types.Image"] = []

    def walk_tree(node_tree: Any) -> None:
        if node_tree is None:
            return
        tkey = _node_key(node_tree)
        if tkey in seen_trees:
            return
        seen_trees.add(tkey)
        for node in getattr(node_tree, "nodes", None) or []:
            ntype = getattr(node, "type", None)
            if ntype == "TEX_IMAGE":
                img = getattr(node, "image", None)
                if img is not None and img.name not in seen_images:
                    seen_images.add(img.name)
                    images.append(img)
            elif ntype == "GROUP":
                walk_tree(getattr(node, "node_tree", None))

    for mat in materials:
        if getattr(mat, "use_nodes", False):
            walk_tree(getattr(mat, "node_tree", None))
    return images


def _downscale_material_images(
    images: Sequence["bpy.types.Image"],
    max_texture_size: int,
    warnings: List[str],
) -> int:
    """In memory only, downscale images larger than `max_texture_size` preserving aspect ratio."""
    if max_texture_size <= 0:
        return 0
    downscaled = 0
    for img in images:
        try:
            w, h = int(img.size[0]), int(img.size[1])
            target = compute_downscale_size(w, h, max_texture_size)
            if target is None:
                continue
            img.scale(target[0], target[1])
            downscaled += 1
        except Exception as exc:
            warnings.append(f"Image '{getattr(img, 'name', '?')}' downscale skipped: {exc}")
    return downscaled


def _gltf_export_kwargs(
    out_path: str,
    apply_modifiers: bool,
    draco: bool,
    image_format: str = DEFAULT_IMAGE_FORMAT,
    image_quality: int = DEFAULT_IMAGE_QUALITY,
) -> Tuple[Dict[str, Any], str]:
    valid_props: Set[str] = set()
    enum_items_by_prop: Dict[str, Sequence[str]] = {}
    try:
        props = bpy.ops.export_scene.gltf.get_rna_type().properties
        valid_props = set(props.keys())
        for key, prop in props.items():
            if getattr(prop, "type", None) == "ENUM":
                enum_items_by_prop[key] = tuple(item.identifier for item in prop.enum_items)
    except Exception:
        valid_props = set()
        enum_items_by_prop = {}

    return resolve_gltf_export_kwargs(
        valid_props=valid_props,
        enum_items_by_prop=enum_items_by_prop,
        out_path=out_path,
        apply_modifiers=apply_modifiers,
        draco=draco,
        image_format=image_format,
        image_quality=image_quality,
    )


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

    max_texture_size = max(0, int(args.max_texture_size))
    image_quality = max(1, min(100, int(args.image_quality)))
    max_subsurf_level = int(args.max_subsurf_level)
    apply_mods = not args.no_apply_modifiers
    warnings: List[str] = []

    # Strict in-memory preview optimizations (source .blend is NEVER saved)
    capped_subsurf_count = _cap_subsurf_modifiers(targets, max_subsurf_level)
    target_materials = _collect_target_materials(targets)
    converted_material_count = _wire_display_principled_materials(target_materials, warnings)
    target_images = _collect_material_images(target_materials)
    downscaled_image_count = _downscale_material_images(target_images, max_texture_size, warnings)

    resolved_image_format = str(args.image_format).upper()
    try:
        kwargs, resolved_image_format = _gltf_export_kwargs(
            out_path,
            apply_modifiers=apply_mods,
            draco=args.draco,
            image_format=args.image_format,
            image_quality=image_quality,
        )
        bpy.ops.export_scene.gltf(**kwargs)
    except Exception as exc:
        if apply_mods:
            warnings.append(f"export_apply=True failed ({exc}); retried with export_apply=False")
            apply_mods = False
            kwargs, resolved_image_format = _gltf_export_kwargs(
                out_path,
                apply_modifiers=False,
                draco=args.draco,
                image_format=args.image_format,
                image_quality=image_quality,
            )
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
        "generator": f"blender-{bpy.app.version_string}-preview-v2",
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
        "maxTextureSize": max_texture_size,
        "imageFormat": resolved_image_format,
        "imageQuality": image_quality,
        "maxSubsurfLevel": max_subsurf_level,
        "cappedSubsurfCount": capped_subsurf_count,
        "convertedMaterialCount": converted_material_count,
        "downscaledImageCount": downscaled_image_count,
        "worldBounds": _world_bbox(targets),
        "warnings": warnings,
    }
    print("MV_GLB_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
