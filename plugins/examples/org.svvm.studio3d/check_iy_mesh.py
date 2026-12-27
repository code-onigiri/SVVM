"""Standalone verification for iy_mesh.py, embedded iy_models and studio_items.

Run with plain Python for decoding/item checks, or with Blender for the full
mesh/material/transform path:
    blender -b --factory-startup --python-exit-code 1 -P check_iy_mesh.py
"""

import base64
import gzip
import importlib.util
import json
import math
import sys
import tempfile
import zlib
from pathlib import Path


def _load(name):
    path = Path(__file__).resolve().parent / f"{name}.py"
    spec = importlib.util.spec_from_file_location(f"check_{name}", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _value(obj, key, default, frame):
    if not isinstance(obj, dict):
        return default
    value = obj.get(key, default)
    if isinstance(value, dict) and isinstance(value.get("Values"), list):
        values = value["Values"]
        return values[0].get("Value", default) if values else default
    return value


def _color(value):
    if not isinstance(value, str):
        return value
    text = value.strip().lstrip("#")
    if len(text) == 8:
        return f"#{text[2:].lower()}{text[:2].lower()}"
    if len(text) == 6:
        return f"#{text.lower()}ff"
    return value


def _dto():
    return {
        "v": 1,
        "sf": "models/source.obj",
        "p": [0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2],
        "u": [0, 0, 1, 0, 0, 1, 0.5, 0.5],
        "f": [[0, 1, 2], [0, 1, 3], [0, 2, 3]],
        "fm": [0, 1, 0],
        "fp": [0, 1, 0],
        "pt": ["Body", "Arm"],
        "fs": [1, 0, 1],
        "fu": [
            [0, 0, 1, 0, 0, 1],
            [0, 0, 1, 0, 0, 0],
            [0, 0, 0, 1, 0, 0],
        ],
        "fn": [
            [0, 0, 1, 0, 0, 1, 0, 0, 1],
            [0, 0, 1, 0, 0, 1, 0, 0, 1],
            [0, 0, 1, 0, 0, 1, 0, 0, 1],
        ],
        "le": [1, 3],
        "m": [
            {
                "n": "BodyMat", "bc": [0.8, 0.2, 0.1, 1.0],
                "ec": [1.0, 0.5, 0.0, 2.0], "mt": 0.3, "rg": 0.4,
                "tr": 0.1, "ir": 1.2, "fo": False, "cb": True, "cs": False,
                "sp": 0, "sf": "body.png", "ng": {"nodes": []},
            },
            {
                "n": "ArmMat", "bc": [0.1, 0.2, 0.8, 0.5],
                "mt": 0.0, "rg": 0.7, "tr": 0.0, "ir": 1.5,
                "fo": True, "cb": False, "cs": True, "sp": 1,
            },
        ],
        "hr": True, "rc": [1, 1, 1], "rs": 0.25,
        "rb": [-1, -1, -1, 3, 3, 3],
    }


def _check_decode(mesh_mod):
    dto = _dto()
    text = "IMSH1:" + json.dumps(dto)
    mesh = mesh_mod.iy_mesh_decode(text)
    assert mesh["format"] == "iy_mesh_v1" and mesh["source_path"] == "models/source.obj"
    assert mesh["positions"] == [float(x) for x in dto["p"]]
    assert mesh["uvs"] == [float(x) for x in dto["u"]]
    assert mesh["faces"] == dto["f"] and mesh["face_materials"] == [0, 1, 0]
    assert mesh["face_parts"] == [0, 1, 0] and mesh["part_names"] == ["Body", "Arm"]
    assert mesh["face_smooth"] == [True, False, True]
    assert mesh["face_uvs"][1] == [0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
    assert mesh["loose_edges"] == [1, 3]
    assert len(mesh["face_normals"]) == 3
    assert mesh["materials"][0]["name"] == "BodyMat"
    assert mesh["materials"][0]["base_color"] == [0.8, 0.2, 0.1, 1.0]
    assert mesh["materials"][0]["emissive_color"] == [1.0, 0.5, 0.0, 2.0]
    assert mesh["materials"][0]["metallic"] == 0.3 and mesh["materials"][0]["roughness"] == 0.4
    assert mesh["materials"][0]["cull_backface"] is True and mesh["materials"][0]["cast_shadow"] is False
    assert mesh["materials"][0]["source_path"] == "body.png"
    assert mesh["materials"][0]["node_graph"] == {"nodes": []}
    assert mesh["materials"][1]["force_opaque"] is True
    assert mesh["materials"][1]["source_part_index"] == 1
    assert mesh["ref_center"] == [1.0, 1.0, 1.0] and mesh["ref_scale"] == 0.25
    assert mesh["ref_min"] == [-1.0, -1.0, -1.0] and mesh["ref_max"] == [3.0, 3.0, 3.0]
    assert mesh["bounds_min"] == [0.0, 0.0, 0.0] and mesh["bounds_max"] == [2.0, 2.0, 2.0]
    assert mesh["geometry_scale"] == 0.5

    raw_json = json.dumps(dto)
    assert mesh_mod.iy_mesh_decode(raw_json)["faces"] == dto["f"]
    gz = gzip.compress(raw_json.encode("utf-8"))
    assert mesh_mod.iy_mesh_decode(gz)["faces"] == dto["f"]
    assert mesh_mod.iy_mesh_decode(zlib.compress(raw_json.encode("utf-8")))["faces"] == dto["f"]
    assert mesh_mod.iy_mesh_decode(base64.b64encode(gz).decode("ascii"))["faces"] == dto["f"]
    assert mesh_mod.iy_mesh_decode(mesh) is mesh

    # Missing ref bounds are captured from geometry, as upstream does after deserialize.
    auto = dict(dto)
    auto.pop("hr")
    auto.pop("rc")
    auto.pop("rs")
    auto.pop("rb")
    auto_mesh = mesh_mod.iy_mesh_decode(json.dumps(auto))
    assert auto_mesh["has_ref_bounds"] is True
    assert auto_mesh["ref_center"] == [1.0, 1.0, 1.0]
    assert auto_mesh["ref_scale"] == 0.5
    assert auto_mesh["ref_min"] == [0.0, 0.0, 0.0]

    # Invalid faces are skipped; missing UVs/materials get upstream defaults.
    minimal = {
        "p": [0, 0, 0, 1, 0, 0, 0, 1, 0],
        "f": [[0, 1, 2], [0, 1, 99], [0, 1]],
    }
    m = mesh_mod.iy_mesh_decode(minimal)
    assert len(m["faces"]) == 1 and m["uvs"] == [0.0] * 6
    assert m["materials"][0]["name"] == "Material" and m["materials"][0]["source_part_index"] == -1

    old_source = mesh_mod._IYMESH_MAX_SOURCE
    old_decoded = mesh_mod._IYMESH_MAX_DECODED
    try:
        mesh_mod._IYMESH_MAX_SOURCE = 32
        try:
            mesh_mod.iy_mesh_decode(text)
        except ValueError:
            pass
        else:
            raise AssertionError("oversized source must be rejected")
        mesh_mod._IYMESH_MAX_SOURCE = old_source
        mesh_mod._IYMESH_MAX_DECODED = 64
        bomb = gzip.compress(("{\"p\":[" + ",".join(["0"] * 200) + "]}").encode("utf-8"))
        try:
            mesh_mod.iy_mesh_decode(bomb)
        except ValueError:
            pass
        else:
            raise AssertionError("oversized decompression must be rejected")
    finally:
        mesh_mod._IYMESH_MAX_SOURCE = old_source
        mesh_mod._IYMESH_MAX_DECODED = old_decoded

    assert mesh_mod.iy_mesh_try_decode("{broken") is None


def _check_items_helpers(items_mod):
    parsed = items_mod._s3d_items_parse_parts(
        "IPRT1:" + json.dumps({"h": ["Body"], "r": {"Arm": "LeftArm"},
                               "t": {"Arm": [1, 2, 3, 0, 0, 90, 1, 1, 1]}})
    )
    assert parsed is not None
    hidden, renamed, transforms = parsed
    assert hidden == {"Body"} and renamed == {"Arm": "LeftArm"}
    assert transforms["Arm"] == [1.0, 2.0, 3.0, 0.0, 0.0, 90.0, 1.0, 1.0, 1.0]
    assert items_mod._s3d_items_name_variants("Arm.001") == {"Arm.001", "Arm"}
    assert items_mod._s3d_items_parse_parts("") is None
    assert items_mod._s3d_items_parse_parts({"hidden": ["A"], "renamed": {}, "transforms": {}}) == ({"A"}, {}, {})


def _check_models(models_mod, mesh_mod):
    models_mod.iy_value = _value
    models_mod.iy_color = _color
    models_mod.iy_mesh_decode = mesh_mod.iy_mesh_decode
    serialized = "IMSH1:" + json.dumps(_dto())
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        model_file = root / "mesh.obj"
        model_file.write_text("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", encoding="utf-8")

        shape = {
            "type": "D3DModelShapeParameter",
            "FilePath": "missing.obj",
            "EmbeddedMeshData": serialized,
            "ModelScale": 150.0,
            "ScaleX": 200.0,
            "LocalRotX": 10.0,
            "LocalRotY": 30.0,
            "LocalRotZ": 20.0,
            "GroundToOrigin": True,
            "TintColor": "#80FF0000",
            "OverrideMaterial": True,
            "Metallic": 0.25,
            "Roughness": 0.75,
            "EmissiveIntensity": 2.0,
            "CullBackface": True,
            "PartVisibilityData": "IPRT1:" + json.dumps({"h": ["Body"], "r": {"Arm": "LeftArm"},
                                                         "t": {"Arm": [1, 2, 3, 0, 0, 90, 1, 1, 1]}}),
            "ModifierStackData": "IMOD1:" + json.dumps({"Items": [{"Type": 10, "Name": "Mirror"}]}),
        }
        item = models_mod.iy_model(shape, 0, root)
        assert item["type"] == "model" and "path" not in item
        assert item["embedded_mesh"]["format"] == "iy_mesh_v1"
        assert item["scale"] == [3.0, 1.5, 1.5]
        assert item["rotation"] == [-10.0, 30.0, -20.0]
        assert item["model_fit"] == "normalize" and item["normalize_size"] is True
        assert item["ground_to_origin"] is True and item["tint"] == "#ff000080"
        assert item["material_override"] is True and item["metallic"] == 0.25
        assert item["roughness"] == 0.75 and item["emissive_intensity"] == 2.0
        assert item["part_visibility"]["hidden"] == ["Body"]
        assert item["modifiers"][0]["type"] == "MIRROR"

        with_path = dict(shape, FilePath="mesh.obj")
        item_with_path = models_mod.iy_model(with_path, 0, root)
        assert Path(item_with_path["path"]) == model_file.resolve()
        assert item_with_path["embedded_mesh"]["format"] == "iy_mesh_v1"

        fallback = dict(shape, FilePath="mesh.obj", EmbeddedMeshData="{broken")
        item_fallback = models_mod.iy_model(fallback, 0, root)
        assert "embedded_mesh" not in item_fallback
        assert Path(item_fallback["path"]) == model_file.resolve()

        try:
            models_mod.iy_model(dict(shape, FilePath="", EmbeddedMeshData="{broken"), 0, root)
        except ValueError:
            pass
        else:
            raise AssertionError("broken embedded mesh without FilePath must raise")

        prim = models_mod.iy_model({
            "ShapeKind": 14, "EmbeddedMeshData": serialized,
            "ModelScale": 50.0, "ScaleY": 200.0,
            "GroundToOrigin": True, "CullBackface": True,
            "PartVisibilityData": "IPRT1:" + json.dumps({"h": ["Arm"]}),
        }, 0, root)
        assert prim["type"] == "model" and prim["embedded_mesh"]["format"] == "iy_mesh_v1"
        assert prim["scale"] == [0.5, 1.0, 0.5]
        assert prim["model_fit"] == "normalize" and prim["unit_scale"] == 100.0
        assert prim["cull_backface"] is True and prim["ground_to_origin"] is True
        assert "tint" not in prim and prim["part_visibility"]["hidden"] == ["Arm"]

        bez = models_mod.iy_model({"ShapeKind": 17, "EmbeddedMeshData": serialized}, 0, root)
        assert bez["type"] == "model" and bez["model_fit"] == "unit"
        assert bez["normalize_size"] is False and bez["unit_scale"] == 1.0


def _check_blender(bpy, models_mod, items_mod, mesh_mod):
    from mathutils import Vector

    items_mod.iy_mesh_decode = mesh_mod.iy_mesh_decode
    items_mod.iy_material = _load("iy_material").iy_material
    models_mod.iy_value = _value
    models_mod.iy_color = _color
    models_mod.iy_mesh_decode = mesh_mod.iy_mesh_decode
    for obj in list(bpy.data.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    scene = bpy.context.scene
    serialized = "IMSH1:" + json.dumps(_dto())
    item = models_mod.iy_model({
        "type": "D3DModelShapeParameter",
        "FilePath": "",
        "EmbeddedMeshData": serialized,
        "GroundToOrigin": True,
        "PartVisibilityData": "IPRT1:" + json.dumps({"h": ["Arm"]}),
    }, 0, Path.cwd())
    items_mod.studio_items(scene, {"items": [item]})
    bpy.context.view_layer.update()

    root = scene.objects[item["name"]]
    body = scene.objects["Body"]
    assert body.type == "MESH" and len(body.data.polygons) == 2
    assert "Arm" not in scene.objects or scene.objects["Arm"].hide_render
    edges = scene.objects.get(f"{item['name']}_edges")
    assert edges is not None and len(edges.data.edges) == 1 and len(edges.data.polygons) == 0

    # normalize uses serialized RefScale: factor 2 * 0.25 = 0.5.
    assert all(abs(a - b) < 1e-6 for a, b in zip(root.scale, (0.5, 0.5, 0.5)))
    axis = scene.objects[f"{item['name']}_axis"]
    assert all(abs(a - b) < 1e-6 for a, b in zip(axis.location, (-1.0, 0.0, -1.0)))
    world = [body.matrix_world @ v.co for v in body.data.vertices]
    bounds_min = [min(v[i] for v in world) for i in range(3)]
    bounds_max = [max(v[i] for v in world) for i in range(3)]
    # Ground pivot at (RefCenter.x, geometry min Y, RefCenter.z) = (1, 0, 1).
    assert all(abs(a - b) < 1e-6 for a, b in zip(bounds_min, (-0.5, 0.0, -0.5))), bounds_min
    assert all(abs(a - b) < 1e-6 for a, b in zip(bounds_max, (0.5, 1.0, 0.5))), bounds_max

    assert body.data.uv_layers.active is not None
    uvs = [tuple(loop.uv) for loop in body.data.uv_layers.active.data]
    assert uvs[0] == (0.0, 0.0) and uvs[1] == (1.0, 0.0) and uvs[2] == (0.0, 1.0)
    assert [poly.use_smooth for poly in body.data.polygons] == [True, True]
    assert "custom_normal" in [a.name for a in body.data.attributes]
    assert not body.data.validate()

    mat = body.data.materials[0]
    bsdf = next(n for n in mat.node_tree.nodes if n.type == 'BSDF_PRINCIPLED')
    base = bsdf.inputs["Base Color"].default_value
    assert abs(base[0] - 0.8) < 1e-5 and abs(base[1] - 0.2) < 1e-5 and abs(base[2] - 0.1) < 1e-5
    assert abs(bsdf.inputs["Roughness"].default_value - 0.4) < 1e-5
    assert abs(bsdf.inputs["Metallic"].default_value - 0.3) < 1e-5
    assert abs(bsdf.inputs["IOR"].default_value - 1.2) < 1e-5
    assert abs(bsdf.inputs["Emission Strength"].default_value - 2.0) < 1e-5
    em = bsdf.inputs["Emission Color"].default_value
    assert abs(em[0] - 1.0) < 1e-5 and abs(em[1] - 0.21404114) < 1e-4
    assert mat.use_backface_culling is True
    if hasattr(body, "visible_shadow"):
        assert body.visible_shadow is False

    # Material tint/override and unit-scale path.
    for obj in list(bpy.data.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    for mesh in list(bpy.data.meshes):
        bpy.data.meshes.remove(mesh)
    for material in list(bpy.data.materials):
        bpy.data.materials.remove(material)
    override_item = models_mod.iy_model({
        "type": "D3DModelShapeParameter",
        "name": "override_model",
        "FilePath": "",
        "EmbeddedMeshData": serialized,
        "TintColor": "#80FF0000",
        "OverrideMaterial": True,
        "Metallic": 0.25,
        "Roughness": 0.75,
        "EmissiveIntensity": 2.0,
        "CullBackface": True,
        "NormalizeSize": False,
        "UnitScale": 50.0,
    }, 0, Path.cwd())
    items_mod.studio_items(scene, {"items": [override_item]})
    bpy.context.view_layer.update()
    override_root = scene.objects[override_item["name"]]
    assert all(abs(a - b) < 1e-6 for a, b in zip(override_root.scale, (0.5, 0.5, 0.5)))
    mat2 = scene.objects["Body"].data.materials[0]
    bsdf2 = next(n for n in mat2.node_tree.nodes if n.type == 'BSDF_PRINCIPLED')
    base2 = bsdf2.inputs["Base Color"].default_value
    assert abs(base2[0] - 0.8) < 1e-5 and abs(base2[1] - 0.0) < 1e-5
    assert abs(bsdf2.inputs["Metallic"].default_value - 0.25) < 1e-5
    assert abs(bsdf2.inputs["Roughness"].default_value - 0.75) < 1e-5
    assert abs(bsdf2.inputs["Emission Strength"].default_value - 4.0) < 1e-5
    assert mat2.use_backface_culling is True


def main():
    mesh_mod = _load("iy_mesh")
    models_mod = _load("iy_models")
    items_mod = _load("items")
    _check_decode(mesh_mod)
    _check_items_helpers(items_mod)
    _check_models(models_mod, mesh_mod)
    try:
        import bpy
    except ImportError:
        bpy = None
    if bpy is not None:
        _check_blender(bpy, models_mod, items_mod, mesh_mod)
    print("iy_mesh checks passed" + (" (Blender)" if bpy is not None else ""))


if __name__ == "__main__":
    main()
