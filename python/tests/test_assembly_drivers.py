"""Exercise ID pointers after extraction, assembly and a fresh Blender reload."""
import subprocess

import pytest

from model_vault_worker.blend_assembly import assemble_blend, extract_blend_part
from model_vault_worker.blender_render import find_blender_executable


def test_shape_key_and_bone_driver_targets(tmp_path):
    exe = find_blender_executable()
    if not exe:
        pytest.skip("Blender required")

    def run(code, *files):
        subprocess.run(
            [exe, "-b", "--factory-startup", "--disable-autoexec", *map(str, files),
             "--python-exit-code", "1", "--python-expr", code],
            cwd=tmp_path, check=True, timeout=90,
        )

    run("""
import bpy, os
body = bpy.data.objects['Cube']
bpy.ops.object.armature_add()
rig = bpy.context.object
def save(name):
    bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(name), copy=True)
save('missing.blend')
body.shape_key_add(name='Basis')
body.shape_key_add(name='Fit')
save('base.blend')
body.shape_key_add(name='Hide sleeve')
bpy.ops.mesh.primitive_plane_add()
part = bpy.context.object
part.name = 'Sleeve'
part.location = (0.5, -0.25, 1.125)
part.modifiers.new('Bind', 'ARMATURE').object = rig
part.shape_key_add(name='Basis')
for name in ('Fit', 'Shoulder', 'Hide sleeve'):
    driver = part.shape_key_add(name=name).driver_add('value').driver
    driver.type = 'AVERAGE'
    var = driver.variables.new()
    if name != 'Shoulder':
        var.type = 'SINGLE_PROP'
        t = var.targets[0]
        t.id_type = 'KEY'
        t.id = body.data.shape_keys
        t.data_path = body.data.shape_keys.key_blocks[name].path_from_id('value')
    else:
        var.type = 'TRANSFORMS'
        t = var.targets[0]
        t.id = rig
        t.bone_target = 'Bone'
        t.transform_type = 'LOC_X'
        t.transform_space = 'LOCAL_SPACE'
save('source.blend')
""")
    part = tmp_path / "part.blend"
    result = extract_blend_part(tmp_path / "source.blend", part, ["Sleeve"], blender_exe=exe)
    assert result["ok"], result
    dst = tmp_path / "assembled.blend"
    failed = assemble_blend(tmp_path / "missing.blend", [part], dst, blender_exe=exe)
    assert failed["errorCode"] == "KEY_SOURCE_MISMATCH", failed
    assert not dst.exists()
    result = assemble_blend(tmp_path / "base.blend", [part], dst, blender_exe=exe)
    assert result["ok"] and result["verified"], result
    run("""
import bpy
o = bpy.data.objects
assert tuple(o['Sleeve'].matrix_world.translation) == (0.5, -0.25, 1.125)
keys = o['Sleeve'].data.shape_keys.key_blocks
for value in (0.7, 0.0):
    o['Cube'].data.shape_keys.key_blocks['Fit'].value = value
    o['Cube']['MV: Hide sleeve'] = value
    o['Cube'].update_tag()
    o['Armature'].pose.bones['Bone'].location.x = value
    bpy.context.view_layer.update()
    for name in ('Fit', 'Shoulder', 'Hide sleeve'):
        assert abs(keys[name].value - value) < 1e-5, (name, keys[name].value)
""", dst)
