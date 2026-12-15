"""Blender-embedded studio thumbnail render script (executed inside Blender `-b`).

Usage (invoked by `blender_render.py`, never saves/mutates the `.blend` file):
    blender -b <file.blend> --factory-startup --python blender_script.py -- \
        --out <output.png> --width 512 --height 512 [--engine workbench|eevee] [--opaque]
"""

from __future__ import annotations

import argparse
import json
import math
import os
import sys
from typing import List, Sequence, Tuple

import bpy  # type: ignore
from mathutils import Matrix, Vector  # type: ignore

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
)


def _parse_args(argv: Sequence[str]) -> argparse.Namespace:
    if "--" in argv:
        script_args = list(argv[argv.index("--") + 1 :])
    else:
        script_args = []

    parser = argparse.ArgumentParser(description="Render studio thumbnail in Blender background mode")
    parser.add_argument("--out", required=True, help="Output PNG file path")
    parser.add_argument("--width", type=int, default=512, help="Output width in pixels")
    parser.add_argument("--height", type=int, default=512, help="Output height in pixels")
    parser.add_argument(
        "--engine",
        choices=("auto", "workbench", "eevee"),
        default="auto",
        help="Render engine preference",
    )
    parser.add_argument("--samples", type=int, default=16, help="Sample count for EEVEE")
    parser.add_argument(
        "--opaque",
        action="store_true",
        help="Use dark studio backdrop instead of transparent PNG background",
    )
    parser.add_argument(
        "--azimuth",
        type=float,
        default=18.0,
        help="Camera horizontal offset in degrees from front (-Y)",
    )
    parser.add_argument(
        "--elevation",
        type=float,
        default=8.0,
        help="Camera vertical elevation in degrees",
    )
    return parser.parse_args(script_args)


def _is_helper_mesh(obj: "bpy.types.Object") -> bool:
    if getattr(obj, "rigid_body", None) is not None:
        return True
    if getattr(obj, "rigid_body_constraint", None) is not None:
        return True
    name_l = obj.name.lower()
    if any(kw in name_l for kw in HELPER_NAME_KEYWORDS):
        return True
    for col in getattr(obj, "users_collection", []):
        col_l = col.name.lower()
        if any(kw in col_l for kw in ("rigid", "joint", "physics", "widget", "wgt", "boneshape", "collider")):
            return True
    # MMD Tools tags rigidbody / joint meshes via custom mmd_type property or parent Empty
    mmd_type = getattr(obj, "mmd_type", None)
    if not mmd_type:
        try:
            mmd_type = obj.get("mmd_type")
        except Exception:
            mmd_type = None
    if mmd_type in ("RIGID_BODY", "JOINT", "ROOT", "TRACK_TARGET"):
        return True
    anc = obj.parent
    seen = set()
    while anc is not None and anc.name not in seen:
        seen.add(anc.name)
        anc_l = anc.name.lower()
        if any(kw in anc_l for kw in ("rigid", "joint", "physics", "widget", "boneshape", "collider")):
            return True
        anc = anc.parent
    return False


def _select_character_meshes(scene: "bpy.types.Scene") -> Tuple[List["bpy.types.Object"], List["bpy.types.Object"]]:
    """Return (target_meshes, helper_meshes_to_hide)."""
    all_meshes = [obj for obj in scene.objects if obj.type == "MESH"]
    if not all_meshes:
        all_meshes = [obj for obj in bpy.data.objects if obj.type == "MESH"]

    visible_meshes = [
        obj for obj in all_meshes if not obj.hide_viewport and not obj.hide_render
    ]
    candidates = visible_meshes if visible_meshes else all_meshes

    primary = [obj for obj in candidates if not _is_helper_mesh(obj)]
    helpers = [obj for obj in all_meshes if _is_helper_mesh(obj)]

    if primary:
        return primary, helpers
    return candidates, []


def _collect_world_bbox_corners(
    scene: "bpy.types.Scene", objects: Sequence["bpy.types.Object"]
) -> List[Vector]:
    depsgraph = bpy.context.evaluated_depsgraph_get()
    corners: List[Vector] = []
    for obj in objects:
        try:
            obj_eval = obj.evaluated_get(depsgraph)
            mat = obj_eval.matrix_world
            for corner in obj_eval.bound_box:
                corners.append(mat @ Vector(corner))
        except Exception:
            mat = obj.matrix_world
            for corner in obj.bound_box:
                corners.append(mat @ Vector(corner))
    return corners


def _setup_studio_camera(
    scene: "bpy.types.Scene",
    corners: Sequence[Vector],
    width: int,
    height: int,
    azimuth_deg: float,
    elevation_deg: float,
) -> Tuple["bpy.types.Object", Vector, float]:
    if corners:
        min_x = min(c.x for c in corners)
        min_y = min(c.y for c in corners)
        min_z = min(c.z for c in corners)
        max_x = max(c.x for c in corners)
        max_y = max(c.y for c in corners)
        max_z = max(c.z for c in corners)
        center = Vector(((min_x + max_x) * 0.5, (min_y + max_y) * 0.5, (min_z + max_z) * 0.5))
        size = Vector((max_x - min_x, max_y - min_y, max_z - min_z))
        # Slight upward framing shift looks more balanced for humanoid characters
        target = Vector((center.x, center.y, center.z + size.z * 0.02))
        radius = max(size.length * 0.5, 0.1)
    else:
        target = Vector((0.0, 0.0, 1.0))
        radius = 1.0

    az = math.radians(azimuth_deg)
    el = math.radians(elevation_deg)
    # Front-3/4 vector pointing from target to camera (characters face -Y in Blender/MMD)
    cam_z = Vector((math.sin(az) * math.cos(el), -math.cos(az) * math.cos(el), math.sin(el))).normalized()
    world_up = Vector((0.0, 0.0, 1.0))
    cam_x = world_up.cross(cam_z)
    if cam_x.length < 1e-6:
        cam_x = Vector((1.0, 0.0, 0.0))
    else:
        cam_x.normalize()
    cam_y = cam_z.cross(cam_x).normalized()

    lens_mm = 50.0
    sensor_width_mm = 36.0
    aspect = max(width, 1) / max(height, 1)
    if aspect >= 1.0:
        tan_hx = (sensor_width_mm * 0.5) / lens_mm
        tan_hy = tan_hx / aspect
    else:
        tan_hy = (sensor_width_mm * 0.5) / lens_mm
        tan_hx = tan_hy * aspect

    margin = 0.86  # Leave ~7% breathing margin on each edge
    req_dist = radius * 2.5
    if corners:
        req_dist = 0.0
        for c in corners:
            rel = c - target
            x_proj = abs(rel.dot(cam_x))
            y_proj = abs(rel.dot(cam_y))
            z_proj = rel.dot(cam_z)
            d_x = z_proj + x_proj / max(margin * tan_hx, 1e-4)
            d_y = z_proj + y_proj / max(margin * tan_hy, 1e-4)
            req_dist = max(req_dist, d_x, d_y)
        req_dist = max(req_dist, radius * 1.15, 0.2)

    cam_pos = target + cam_z * req_dist

    cam_data = bpy.data.cameras.new(name="MV_ThumbCamData")
    cam_data.lens = lens_mm
    cam_data.sensor_width = sensor_width_mm
    cam_data.sensor_fit = "AUTO"
    cam_data.clip_start = max(0.005, req_dist * 0.01)
    cam_data.clip_end = max(1000.0, req_dist * 25.0)

    cam_obj = bpy.data.objects.new(name="MV_ThumbCam", object_data=cam_data)
    scene.collection.objects.link(cam_obj)

    rot_mat = Matrix((
        (cam_x.x, cam_y.x, cam_z.x, 0.0),
        (cam_x.y, cam_y.y, cam_z.y, 0.0),
        (cam_x.z, cam_y.z, cam_z.z, 0.0),
        (0.0, 0.0, 0.0, 1.0),
    ))
    cam_obj.matrix_world = Matrix.Translation(cam_pos) @ rot_mat
    scene.camera = cam_obj
    return cam_obj, target, radius


def _add_area_light(
    scene: "bpy.types.Scene",
    name: str,
    location: Vector,
    target: Vector,
    energy: float,
    size: float,
    color: Tuple[float, float, float],
) -> None:
    light_data = bpy.data.lights.new(name=name, type="AREA")
    light_data.energy = energy
    light_data.size = size
    light_data.color = color
    light_obj = bpy.data.objects.new(name=name, object_data=light_data)
    scene.collection.objects.link(light_obj)
    light_obj.location = location
    direction = (target - location).normalized()
    light_obj.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()


def _setup_three_point_lighting(
    scene: "bpy.types.Scene", target: Vector, radius: float
) -> None:
    # Hide existing scene lights so harsh/broken scene lights do not blow out the thumbnail
    for obj in scene.objects:
        if obj.type == "LIGHT":
            obj.hide_render = True

    scale = max(radius, 0.25)
    energy_scale = scale * scale

    # Key light (front-right, slightly elevated, warm-neutral)
    _add_area_light(
        scene,
        "MV_KeyLight",
        target + Vector((scale * 2.2, -scale * 2.6, scale * 2.0)),
        target,
        energy=180.0 * energy_scale,
        size=scale * 1.8,
        color=(1.0, 0.98, 0.95),
    )
    # Fill light (front-left, softer cool fill)
    _add_area_light(
        scene,
        "MV_FillLight",
        target + Vector((-scale * 2.5, -scale * 1.8, scale * 0.9)),
        target,
        energy=75.0 * energy_scale,
        size=scale * 2.4,
        color=(0.88, 0.93, 1.0),
    )
    # Rim light (back-top silhouette separation)
    _add_area_light(
        scene,
        "MV_RimLight",
        target + Vector((-scale * 1.2, scale * 2.8, scale * 2.2)),
        target,
        energy=140.0 * energy_scale,
        size=scale * 1.5,
        color=(0.94, 0.97, 1.0),
    )


def _select_render_engine(scene: "bpy.types.Scene", engine_pref: str) -> str:
    """Assign preferred render engine cleanly across Blender 3.x / 4.x / 5.x.

    Note: `render.engine` uses a dynamic RNA enum in Blender, so static `enum_items`
    may omit `BLENDER_WORKBENCH` / `BLENDER_EEVEE_NEXT`. Try assignment directly.
    """
    if engine_pref == "eevee":
        candidates = ("BLENDER_EEVEE_NEXT", "BLENDER_EEVEE", "BLENDER_WORKBENCH")
    else:
        candidates = ("BLENDER_WORKBENCH", "BLENDER_EEVEE_NEXT", "BLENDER_EEVEE")

    for cand in candidates:
        try:
            scene.render.engine = cand
            return scene.render.engine
        except (TypeError, ValueError):
            continue
    return scene.render.engine


def _configure_render(
    scene: "bpy.types.Scene",
    out_path: str,
    width: int,
    height: int,
    engine_pref: str,
    samples: int,
    opaque: bool,
    target: Vector,
    radius: float,
) -> str:
    chosen = _select_render_engine(scene, engine_pref)

    if chosen == "BLENDER_WORKBENCH":
        shading = scene.display.shading
        try:
            shading.light = "STUDIO"
        except Exception:
            pass
        try:
            shading.color_type = "TEXTURE"
        except Exception:
            pass
        try:
            shading.show_cavity = True
            shading.cavity_type = "BOTH"
        except Exception:
            pass
        try:
            shading.show_specular_highlight = True
        except Exception:
            pass
        try:
            shading.show_backface_culling = False
        except Exception:
            pass
    else:
        _setup_three_point_lighting(scene, target, radius)
        try:
            scene.eevee.taa_render_samples = max(4, samples)
        except Exception:
            pass

    scene.render.film_transparent = not opaque
    if opaque:
        if scene.world is None:
            scene.world = bpy.data.worlds.new("MV_StudioWorld")
        try:
            scene.world.use_nodes = False
            scene.world.color = (0.07, 0.08, 0.11)
        except Exception:
            pass

    scene.render.resolution_x = max(16, width)
    scene.render.resolution_y = max(16, height)
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGB" if opaque else "RGBA"
    try:
        scene.render.image_settings.compression = 15
    except Exception:
        pass

    out_dir = os.path.dirname(os.path.abspath(out_path))
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)
    scene.render.filepath = os.path.abspath(out_path)
    return chosen


def main() -> int:
    args = _parse_args(sys.argv)
    scene = bpy.context.scene

    target_meshes, helper_meshes = _select_character_meshes(scene)
    for helper in helper_meshes:
        try:
            helper.hide_render = True
        except Exception:
            pass

    corners = _collect_world_bbox_corners(scene, target_meshes)
    _cam, target, radius = _setup_studio_camera(
        scene,
        corners=corners,
        width=args.width,
        height=args.height,
        azimuth_deg=args.azimuth,
        elevation_deg=args.elevation,
    )

    chosen_engine = _configure_render(
        scene,
        out_path=args.out,
        width=args.width,
        height=args.height,
        engine_pref=args.engine,
        samples=args.samples,
        opaque=args.opaque,
        target=target,
        radius=radius,
    )

    bpy.ops.render.render(write_still=True)

    payload = {
        "ok": True,
        "outputPath": os.path.abspath(args.out),
        "width": args.width,
        "height": args.height,
        "engine": chosen_engine,
        "meshCount": len(target_meshes),
        "hiddenHelperCount": len(helper_meshes),
    }
    print("MV_RENDER_RESULT:" + json.dumps(payload, ensure_ascii=False), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
