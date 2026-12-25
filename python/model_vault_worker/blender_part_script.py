"""Blender-embedded read-only `.blend` part & dependency indexer (M4).

Executed inside Blender background mode with strict safety flags:
    blender -b <file.blend> --factory-startup --disable-autoexec --python blender_part_script.py -- [--slot-rules-json <path>]

NEVER mutates or saves the source `.blend` file. Emits `MV_PARTS_RESULT:<json>` to stdout.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

try:
    import bpy  # type: ignore
    from mathutils import Vector  # type: ignore
except ImportError:  # pragma: no cover - allows pure-Python unit tests outside Blender
    bpy = None  # type: ignore[assignment]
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

# Built-in slot specificity order from frozen spec #98 Section 1
# (`head` cleanly split out of `body`; `accessory` precedes `head` so `eyepatch` -> `accessory`)
BUILTIN_SPECIFICITY_ORDER: Tuple[str, ...] = (
    "hair",
    "shoes",
    "accessory",
    "outfit",
    "top",
    "bottom",
    "head",
    "body",
    "material",
    "physics",
)

BUILTIN_SLOT_KEYS: Set[str] = set(BUILTIN_SLOT_KEYS_LIST := (*BUILTIN_SPECIFICITY_ORDER, "other"))

# Default slot classification rules (ordered by BUILTIN_SPECIFICITY_ORDER)
SLOT_RULES: Sequence[Tuple[str, Sequence[str]]] = (
    (
        "hair",
        (
            "hair",
            "bangs",
            "ponytail",
            "braid",
            "ahoge",
            "twin",
            "髪",
            "发",
            "辮",
            "辫",
            "刘海",
            "前髪",
            "後髪",
            "后发",
            "鬓",
            "髻",
            "ツイン",
            "ポニテ",
        ),
    ),
    (
        "shoes",
        ("shoe", "boot", "heel", "sandal", "slipper", "footwear", "鞋", "靴", "履", "高跟"),
    ),
    (
        "accessory",
        (
            "eye_mask",
            "eyemask",
            "eyepatch",
            "mask",
            "lace",
            "ribbon",
            "bow",
            "pin",
            "clip",
            "hat",
            "cap",
            "crown",
            "tiara",
            "glasses",
            "glove",
            "collar",
            "choker",
            "ear",
            "earring",
            "ring",
            "necklace",
            "bracelet",
            "badge",
            "buckle",
            "horn",
            "wing",
            "tail",
            "belt",
            "cuff",
            "flower",
            "petal",
            "bell",
            "chain",
            "acc",
            "眼罩",
            "蕾丝",
            "花边",
            "头饰",
            "发饰",
            "饰",
            "飾",
            "配饰",
            "飘带",
            "丝带",
            "蝴蝶结",
            "手套",
            "颈",
            "项链",
            "耳环",
            "挂件",
            "吊坠",
            "腰带",
            "腰封",
            "帯",
            "领",
            "扣",
            "镶边",
        ),
    ),
    (
        "outfit",
        (
            "dress",
            "qipao",
            "cheongsam",
            "outfit",
            "costume",
            "suit",
            "uniform",
            "swimsuit",
            "bodysuit",
            "pajama",
            "sleepwear",
            "racing",
            "旗袍",
            "连衣裙",
            "衣装",
            "套装",
            "礼服",
            "赛车服",
            "制服",
            "衣裙",
            "服",
        ),
    ),
    (
        "top",
        (
            "shirt",
            "top",
            "blouse",
            "coat",
            "jacket",
            "sweater",
            "hoodie",
            "cardigan",
            "vest",
            "sleeve",
            "bra",
            "camisole",
            "shawl",
            "cape",
            "cloak",
            "上衣",
            "内衣",
            "睡衣",
            "毛衣",
            "卫衣",
            "衬衫",
            "外套",
            "外衫",
            "马甲",
            "内搭",
            "吊带",
            "披肩",
            "斗篷",
            "袖",
            "胸衣",
            "衫",
            "胸",
        ),
    ),
    (
        "bottom",
        (
            "skirt",
            "pant",
            "pants",
            "short",
            "shorts",
            "trouser",
            "trousers",
            "jeans",
            "underwear",
            "panty",
            "brief",
            "sock",
            "stocking",
            "tight",
            "legging",
            "garter",
            "下装",
            "裙",
            "裤",
            "安全裤",
            "内裤",
            "短裤",
            "袜",
            "丝袜",
            "腿环",
        ),
    ),
    (
        "head",
        (
            "head",
            "face",
            "eye",
            "iris",
            "pupil",
            "eyelash",
            "lash",
            "brow",
            "mouth",
            "tooth",
            "teeth",
            "tongue",
            "blush",
            "cheek",
            "原头",
            "头部",
            "头模",
            "头皮",
            "头顶",
            "素头",
            "裸头",
            "头骨",
            "脸",
            "顔",
            "目",
            "眼",
            "瞳",
            "睫",
            "眉",
            "口",
            "齿",
            "歯",
            "舌",
            "白目",
            "含泪",
            "泪",
            "潮红",
            "浅绯",
            "红晕",
            "頬",
            "まつげ",
            "まゆ",
            "ハイライト",
        ),
    ),
    (
        "body",
        (
            "body",
            "base",
            "skin",
            "nail",
            "hand",
            "arm",
            "leg",
            "foot",
            "素体",
            "身体",
            "躯干",
            "体",
            "肌",
            "爪",
            "指甲",
            "乳头",
            "肩头",
            "指头",
            "脚趾",
            "趾甲",
            "骨头",
            "锁骨",
            "乳",
            "臀",
            "腰",
            "背",
            "腹",
            "局部结构",
            "体毛",
        ),
    ),
    ("material", ("mat", "material", "shader", "toon", "spa", "sph", "材质", "着色")),
    ("physics", ("physics", "rigid", "joint", "phys", "物理", "刚体")),
)


def normalize_slot_rules(raw: Any) -> List[Tuple[str, Tuple[str, ...]]]:
    """Normalize slot rules JSON into ordered `(slot_key, keywords)` tuples.

    Evaluation specificity order:
      1. Custom slots (`builtin == False`) in declared order
      2. Built-in slots in `BUILTIN_SPECIFICITY_ORDER` (missing built-ins merged from defaults)
      3. Fallback `"other"` (handled by `_guess_slot`)
    """
    default_map: Dict[str, Tuple[str, ...]] = {
        key: tuple(kw.lower() for kw in kws if kw) for key, kws in SLOT_RULES
    }

    entries: Any = raw
    if isinstance(raw, dict):
        if "slots" in raw and isinstance(raw["slots"], list):
            entries = raw["slots"]
        else:
            # Mapping form: {"ears": ["ear", "猫耳"], ...}
            entries = [
                {"key": k, "keywords": v, "builtin": str(k).strip().lower() in BUILTIN_SLOT_KEYS}
                for k, v in raw.items()
            ]

    if not isinstance(entries, list):
        return [(k, default_map[k]) for k in BUILTIN_SPECIFICITY_ORDER]

    custom_rules: List[Tuple[str, Tuple[str, ...]]] = []
    seen_custom: Set[str] = set()
    builtin_overrides: Dict[str, Tuple[str, ...]] = {}

    for item in entries:
        if not isinstance(item, dict):
            continue
        key = str(item.get("key") or "").strip().lower()
        if not key or key == "other":
            continue
        raw_kws = item.get("keywords")
        if not isinstance(raw_kws, (list, tuple)):
            raw_kws = []
        kws: List[str] = []
        seen_kw: Set[str] = set()
        for kw in raw_kws:
            if isinstance(kw, str):
                kw_l = kw.strip().lower()
                if kw_l and kw_l not in seen_kw:
                    seen_kw.add(kw_l)
                    kws.append(kw_l)

        is_builtin = bool(item.get("builtin", key in BUILTIN_SLOT_KEYS)) and key in BUILTIN_SLOT_KEYS
        if is_builtin:
            builtin_overrides[key] = tuple(kws)
        else:
            if key not in seen_custom:
                seen_custom.add(key)
                custom_rules.append((key, tuple(kws)))

    ordered: List[Tuple[str, Tuple[str, ...]]] = list(custom_rules)
    for key in BUILTIN_SPECIFICITY_ORDER:
        ordered.append((key, builtin_overrides.get(key, default_map[key])))
    return ordered


def load_slot_rules(path: Optional[str]) -> List[Tuple[str, Tuple[str, ...]]]:
    """Load and normalize slot classification rules from an optional JSON file."""
    if not path:
        return [(k, tuple(kw.lower() for kw in kws)) for k, kws in SLOT_RULES]
    with open(path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    return normalize_slot_rules(data)


def _guess_slot(
    name: str,
    col_paths: Sequence[str],
    mat_names: Sequence[str],
    slot_rules: Optional[Sequence[Tuple[str, Sequence[str]]]] = None,
) -> Tuple[str, float]:
    rules = slot_rules if slot_rules is not None else SLOT_RULES

    name_l = name.lower()
    for slot, keywords in rules:
        if any(kw in name_l for kw in keywords):
            return slot, 0.88

    col_text = " ".join(col_paths).lower()
    for slot, keywords in rules:
        if any(kw in col_text for kw in keywords):
            return slot, 0.72

    mat_text = " ".join(mat_names).lower()
    for slot, keywords in rules:
        if any(kw in mat_text for kw in keywords):
            return slot, 0.62

    return "other", 0.45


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


def _helper_reason(obj: "bpy.types.Object", col_paths: Sequence[str]) -> Optional[str]:
    if obj.type != "MESH":
        return f"non_mesh:{obj.type}"

    if getattr(obj, "rigid_body", None) is not None:
        return "physics:RIGID_BODY"
    if getattr(obj, "rigid_body_constraint", None) is not None:
        return "physics:RIGID_BODY_CONSTRAINT"

    mmd_type = _mmd_type_of(obj)
    if mmd_type in ("RIGID_BODY", "JOINT", "ROOT", "TRACK_TARGET"):
        return f"mmd_helper:{mmd_type}"

    # Walk parent chain: under --factory-startup without mmd_tools, MMD rigidbodies/joints
    # live under Empty containers named "rigidbodies" / "joints".
    anc = obj.parent
    seen: Set[str] = set()
    while anc is not None and anc.name not in seen:
        seen.add(anc.name)
        anc_mmd = _mmd_type_of(anc)
        if anc_mmd in ("RIGID_BODY", "JOINT"):
            return f"parent_mmd:{anc_mmd}"
        anc_l = anc.name.lower()
        for kw in HELPER_ANCESTOR_KEYWORDS:
            if kw in anc_l:
                return f"parent_helper:{anc.name}"
        anc = anc.parent

    name_l = obj.name.lower()
    for kw in HELPER_NAME_KEYWORDS:
        if kw in name_l:
            return f"helper_name:{kw}"
    if re.search(r"(^|[._-])(rb|j|jnt|col|wgt|cs)([._-]|$)", name_l):
        return "helper_token"

    for cp in col_paths:
        cp_l = cp.lower()
        for kw in HELPER_COLLECTION_KEYWORDS:
            if kw in cp_l:
                return f"helper_collection:{kw}"

    mesh = obj.data
    if mesh is None or len(mesh.vertices) == 0 or len(mesh.polygons) == 0:
        return "empty_mesh"

    return None


def _extract_material_images(mat: Optional["bpy.types.Material"]) -> List[str]:
    if mat is None:
        return []
    images: Set[str] = set()
    if getattr(mat, "use_nodes", False) and mat.node_tree is not None:
        for node in mat.node_tree.nodes:
            if node.type == "TEX_IMAGE" and getattr(node, "image", None) is not None:
                img = node.image
                images.add(img.filepath or img.name)
            elif node.type == "GROUP" and getattr(node, "node_tree", None) is not None:
                for sub in node.node_tree.nodes:
                    if sub.type == "TEX_IMAGE" and getattr(sub, "image", None) is not None:
                        img = sub.image
                        images.add(img.filepath or img.name)
    return sorted(images)


def _find_armature(obj: "bpy.types.Object") -> Optional[str]:
    for mod in obj.modifiers:
        if mod.type == "ARMATURE" and getattr(mod, "object", None) is not None:
            return mod.object.name
    if obj.parent is not None and obj.parent.type == "ARMATURE":
        return obj.parent.name
    return None


def _collect_drivers(obj: "bpy.types.Object") -> List[Dict[str, Any]]:
    drivers: List[Dict[str, Any]] = []
    sources = [obj.animation_data]
    mesh = obj.data
    if mesh is not None:
        sources.append(getattr(mesh, "animation_data", None))
        sk = getattr(mesh, "shape_keys", None)
        if sk is not None:
            sources.append(getattr(sk, "animation_data", None))

    for anim in sources:
        if anim is None or not getattr(anim, "drivers", None):
            continue
        for fcurve in anim.drivers:
            drv = fcurve.driver
            targets: List[str] = []
            for var in getattr(drv, "variables", []):
                for t in getattr(var, "targets", []):
                    if getattr(t, "id", None) is not None:
                        targets.append(t.id.name)
            drivers.append(
                {
                    "dataPath": fcurve.data_path,
                    "expression": getattr(drv, "expression", ""),
                    "targets": sorted(set(targets)),
                }
            )
    return drivers


def _world_bbox(obj: "bpy.types.Object") -> Optional[Dict[str, List[float]]]:
    try:
        corners = [obj.matrix_world @ Vector(c) for c in obj.bound_box]
        if not corners:
            return None
        return {
            "min": [round(min(c.x for c in corners), 5), round(min(c.y for c in corners), 5), round(min(c.z for c in corners), 5)],
            "max": [round(max(c.x for c in corners), 5), round(max(c.y for c in corners), 5), round(max(c.z for c in corners), 5)],
        }
    except Exception:
        return None


def _parse_args(argv: Sequence[str]) -> argparse.Namespace:
    script_args = list(argv[argv.index("--") + 1 :]) if "--" in argv else []
    parser = argparse.ArgumentParser(description="Read-only Blender part & dependency indexer")
    parser.add_argument(
        "--slot-rules-json",
        dest="slot_rules_json",
        default=None,
        help="Optional JSON file containing custom/built-in PartSlotDefinition rules",
    )
    return parser.parse_args(script_args)


def main() -> int:
    if bpy is None:
        raise RuntimeError("blender_part_script.main() must be executed inside Blender")

    args = _parse_args(sys.argv)
    slot_rules = load_slot_rules(args.slot_rules_json)

    scene = bpy.context.scene
    col_map = _build_collection_map(scene)

    parts: List[Dict[str, Any]] = []
    excluded_helpers: List[Dict[str, Any]] = []
    armatures: List[Dict[str, Any]] = []
    physics_objects: List[Dict[str, Any]] = []

    for obj in bpy.data.objects:
        cols = col_map.get(obj.name, [])

        if obj.type == "ARMATURE" and obj.data is not None:
            bones = list(obj.data.bones)
            armatures.append(
                {
                    "name": obj.name,
                    "boneCount": len(bones),
                    "rootBones": [b.name for b in bones if b.parent is None][:32],
                    "collectionPaths": cols,
                }
            )

        # Record physics proxies / modifiers separately for dependency tracking
        mmd_type = _mmd_type_of(obj)
        has_rigid = getattr(obj, "rigid_body", None) is not None
        has_rbc = getattr(obj, "rigid_body_constraint", None) is not None
        if mmd_type in ("RIGID_BODY", "JOINT") or has_rigid or has_rbc:
            physics_objects.append(
                {
                    "name": obj.name,
                    "kind": mmd_type or ("RIGID_BODY_CONSTRAINT" if has_rbc else "RIGID_BODY"),
                    "collectionPaths": cols,
                    "parentName": obj.parent.name if obj.parent else None,
                    "parentBone": obj.parent_bone or None,
                }
            )

        reason = _helper_reason(obj, cols)
        if reason is not None:
            excluded_helpers.append({"name": obj.name, "type": obj.type, "reason": reason})
            continue

        mesh = obj.data
        vertex_count = len(mesh.vertices)
        face_count = len(mesh.polygons)

        # Per-material-slot face counts and textures
        slot_face_counts: Dict[int, int] = {}
        for poly in mesh.polygons:
            idx = poly.material_index
            slot_face_counts[idx] = slot_face_counts.get(idx, 0) + 1

        material_slots: List[Dict[str, Any]] = []
        mat_names: List[str] = []
        all_textures: Set[str] = set()
        for idx, slot in enumerate(obj.material_slots):
            mat = slot.material
            m_name = mat.name if mat is not None else f"<empty_slot_{idx}>"
            mat_names.append(m_name)
            texs = _extract_material_images(mat)
            all_textures.update(texs)
            material_slots.append(
                {
                    "index": idx,
                    "name": m_name,
                    "faceCount": slot_face_counts.get(idx, 0),
                    "textures": texs,
                }
            )

        sk = getattr(mesh, "shape_keys", None)
        shape_key_names = [kb.name for kb in sk.key_blocks] if sk is not None else []
        vg_names = [vg.name for vg in obj.vertex_groups]
        uv_layers = [uv.name for uv in getattr(mesh, "uv_layers", [])]
        color_attrs = [ca.name for ca in getattr(mesh, "color_attributes", [])]
        armature_name = _find_armature(obj)

        modifiers = []
        for mod in obj.modifiers:
            target_obj = getattr(mod, "object", None)
            modifiers.append(
                {
                    "name": mod.name,
                    "type": mod.type,
                    "targetObject": target_obj.name if target_obj is not None else None,
                }
            )

        drivers = _collect_drivers(obj)
        constraints = [{"name": c.name, "type": c.type} for c in obj.constraints]
        slot_guess, confidence = _guess_slot(obj.name, cols, mat_names, slot_rules=slot_rules)

        warnings: List[str] = []
        needs_review = False
        if len(material_slots) >= 6:
            needs_review = True
            warnings.append(
                f"Multi-material merged mesh ({len(material_slots)} material slots); confirm split before L2 extraction"
            )
            confidence = min(confidence, 0.65)
        if obj.hide_viewport or obj.hide_render:
            warnings.append("Mesh is hidden in viewport or render")
        if armature_name is None and len(vg_names) > 0:
            warnings.append("Has vertex groups without an active Armature modifier or Armature parent")

        fp_src = json.dumps(
            {
                "name": obj.name,
                "v": vertex_count,
                "f": face_count,
                "mats": sorted(mat_names),
                "arm": armature_name,
            },
            sort_keys=True,
            ensure_ascii=False,
        ).encode("utf-8")
        fingerprint = hashlib.sha256(fp_src).hexdigest()[:24]

        parts.append(
            {
                "objectName": obj.name,
                "collectionPaths": cols,
                "slotGuess": slot_guess,
                "confidence": round(confidence, 3),
                "needsReview": needs_review,
                "warnings": warnings,
                "fingerprint": fingerprint,
                "vertexCount": vertex_count,
                "faceCount": face_count,
                "materialCount": len(material_slots),
                "materialSlots": material_slots,
                "uvLayers": uv_layers,
                "vertexColorLayers": color_attrs,
                "shapeKeyCount": len(shape_key_names),
                "shapeKeys": shape_key_names,
                "vertexGroupCount": len(vg_names),
                "vertexGroups": vg_names[:128],
                "armatureName": armature_name,
                "parentName": obj.parent.name if obj.parent else None,
                "modifiers": modifiers,
                "driverCount": len(drivers),
                "drivers": drivers[:64],
                "constraints": constraints,
                "textures": sorted(all_textures),
                "hiddenInViewport": bool(obj.hide_viewport),
                "hiddenInRender": bool(obj.hide_render),
                "worldBounds": _world_bbox(obj),
            }
        )

    images: List[Dict[str, Any]] = []
    for img in bpy.data.images:
        if img.name in ("Render Result", "Viewer Node"):
            continue
        abs_fp = bpy.path.abspath(img.filepath) if img.filepath else ""
        images.append(
            {
                "name": img.name,
                "filepath": img.filepath,
                "packed": img.packed_file is not None,
                "existsOnDisk": bool(abs_fp and os.path.isfile(abs_fp)),
                "width": int(img.size[0]) if len(img.size) >= 2 else 0,
                "height": int(img.size[1]) if len(img.size) >= 2 else 0,
            }
        )

    libraries = [
        {"name": lib.name, "filepath": lib.filepath}
        for lib in bpy.data.libraries
    ]

    result = {
        "ok": True,
        "schemaVersion": 1,
        "blenderVersion": bpy.app.version_string,
        "blendPath": bpy.data.filepath,
        "slotRulesApplied": [k for k, _ in slot_rules],
        "partCount": len(parts),
        "parts": parts,
        "armatures": armatures,
        "images": images,
        "libraries": libraries,
        "physicsObjectCount": len(physics_objects),
        "physicsObjects": physics_objects[:128],
        "excludedHelperCount": len(excluded_helpers),
        "excludedHelpers": excluded_helpers[:128],
    }
    print("MV_PARTS_RESULT:" + json.dumps(result, ensure_ascii=False), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
