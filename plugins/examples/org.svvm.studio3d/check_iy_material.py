"""Standalone Blender verification for iy_material.py.

Run:
  blender -b --factory-startup --python-exit-code 1 --python check_iy_material.py
"""

import importlib.util
import math
from pathlib import Path


def _load():
    path = Path(__file__).resolve().parent / "iy_material.py"
    spec = importlib.util.spec_from_file_location("iy_material_check", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _make_material(bpy):
    mat = bpy.data.materials.new("iy_material_check")
    mat.use_nodes = True
    mat.diffuse_color = (0.2, 0.4, 0.6, 1.0)
    mat.use_backface_culling = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    out = nodes.get("Material Output")
    if out is None:
        out = nodes.new("ShaderNodeOutputMaterial")
    bsdf = nodes.get("Principled BSDF")
    if bsdf is None:
        bsdf = nodes.new("ShaderNodeBsdfPrincipled")
        links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return mat


def _snapshot(mat):
    return (
        sorted(node.name for node in mat.node_tree.nodes),
        sorted(
            (link.from_node.name, link.from_socket.identifier, link.to_node.name, link.to_socket.identifier)
            for link in mat.node_tree.links
        ),
    )


def _node_of_type(mat, bl_id):
    for node in mat.node_tree.nodes:
        if node.bl_idname == bl_id:
            return node
    return None


def _sock(collection, identifier):
    for sock in collection:
        if sock.identifier == identifier:
            return sock
    return None


def _no_drivers(mat):
    ad = mat.node_tree.animation_data
    if ad is None:
        return True
    return not ad.drivers and ad.action is None


def _assert_unchanged(m, mat, graph, root):
    before = _snapshot(mat)
    assert m.iy_material(mat, graph, root) is False
    assert _snapshot(mat) == before


def main():
    import bpy

    m = _load()
    root = Path(__file__).resolve().parent

    mat = _make_material(bpy)
    graph = {
        "NextNodeId": 5,
        "BakeResolution": 512,
        "Nodes": [
            {
                "Id": 1, "Type": 21, "X": 30.0, "Y": 70.0,
                "FloatParams": {"Scale": 18.0, "Detail": 6.0, "Roughness": 0.55},
                "StringParams": {"Dimension": "3D", "NoiseType": "fBM"},
                "BoolParams": {"Normalize": True},
            },
            {
                "Id": 2, "Type": 41, "X": 280.0, "Y": 120.0,
                "FloatParams": {"Strength": 1.0, "Distance": 0.25},
                "BoolParams": {"Invert": True},
            },
            {
                "Id": 3, "Type": 1, "X": 510.0, "Y": 40.0,
                "ColorParams": {
                    "BaseColor": [0.8, 0.2, 0.1, 1.0],
                    "EmissionColor": [0.1, 0.2, 0.3, 1.0],
                },
                "FloatParams": {
                    "Metallic": 0.25, "Roughness": 0.35, "Ior": 1.45,
                    "Transmission": 0.1, "EmissionStrength": 2.0,
                    "SubsurfaceWeight": 0.2,
                },
            },
            {"Id": 4, "Type": 0, "X": 790.0, "Y": 90.0},
        ],
        "Links": [
            {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 2, "ToSocket": "Height"},
            {"FromNodeId": 2, "FromSocket": "Normal", "ToNodeId": 3, "ToSocket": "Normal"},
            {"FromNodeId": 3, "FromSocket": "BSDF", "ToNodeId": 4, "ToSocket": "Surface"},
        ],
    }
    assert m.iy_material(mat, graph, root) is True
    assert len(mat.node_tree.nodes) == 4 and len(mat.node_tree.links) == 3
    noise = _node_of_type(mat, "ShaderNodeTexNoise")
    bump = _node_of_type(mat, "ShaderNodeBump")
    bsdf = _node_of_type(mat, "ShaderNodeBsdfPrincipled")
    out = _node_of_type(mat, "ShaderNodeOutputMaterial")
    assert noise is not None and bump is not None and bsdf is not None and out is not None
    assert abs(noise.inputs["Scale"].default_value - 18.0) < 1e-6
    assert abs(noise.inputs["Detail"].default_value - 6.0) < 1e-6
    assert noise.noise_dimensions == "3D" and noise.noise_type == "FBM"
    assert bump.invert is True and abs(bump.inputs["Distance"].default_value - 0.25) < 1e-6
    assert abs(bsdf.inputs["Metallic"].default_value - 0.25) < 1e-6
    assert abs(bsdf.inputs["Roughness"].default_value - 0.35) < 1e-6
    assert abs(bsdf.inputs["IOR"].default_value - 1.45) < 1e-6
    assert abs(bsdf.inputs["Transmission Weight"].default_value - 0.1) < 1e-6
    assert abs(bsdf.inputs["Emission Strength"].default_value - 2.0) < 1e-6
    assert abs(bsdf.inputs["Subsurface Weight"].default_value - 0.2) < 1e-6
    assert all(abs(a - b) < 1e-6 for a, b in zip(bsdf.inputs["Base Color"].default_value, (0.8, 0.2, 0.1, 1.0)))
    assert noise.outputs["Color"].links[0].to_node == bump
    assert bump.outputs["Normal"].links[0].to_node == bsdf
    assert bsdf.outputs["BSDF"].links[0].to_node == out
    assert all(abs(a - b) < 1e-6 for a, b in zip(mat.diffuse_color, (0.2, 0.4, 0.6, 1.0)))
    assert mat.use_backface_culling is True and _no_drivers(mat)

    # Invalid/empty/oversized graphs must leave the existing material intact.
    for bad in (
        None, {}, {"Nodes": []}, {"Nodes": "bad"},
        {"Nodes": [{"Id": 1, "Type": 0}]},
        {"Nodes": [{"Id": 1, "Type": 1}, {"Id": 1, "Type": 0}]},
        {"Nodes": [{"Id": 1, "Type": 1}], "Links": []},
        {"Nodes": [{"Id": 1, "Type": 9999}, {"Id": 2, "Type": 0}],
         "Links": [{"FromNodeId": 1, "FromSocket": "Time", "ToNodeId": 2, "ToSocket": "Surface"}]},
        {"Nodes": [{"Id": i, "Type": 1} for i in range(m._IYM_MAX_NODES + 1)],
         "Links": []},
    ):
        _assert_unchanged(m, mat, bad, root)

    # Preset-style graph: ColorRamp constant, MixColor, Mapping, Math, MixValue,
    # animated TimeInfo and camelCase/string type forms.
    graph2 = {
        "nodes": [
            {"id": 10, "type": "NoiseTexture", "x": 0, "y": 0,
             "floatParams": {"Scale": 6.0, "Distortion": 0.6},
             "stringParams": {"NoiseType": "Ridged"}},
            {"id": 11, "type": 31, "x": 200, "y": 0,
             "stringParams": {"Interpolation": "Constant"},
             "rampStops": [
                 {"Position": 0.2, "Color": [0.08, 0.20, 0.55, 1.0]},
                 {"Position": 0.55, "Color": [0.15, 0.72, 0.85, 1.0]},
                 {"Position": 0.82, "Color": [0.96, 0.88, 0.65, 1.0]},
             ]},
            {"id": 12, "type": 30, "x": 400, "y": 0,
             "stringParams": {"BlendType": "Multiply"}, "boolParams": {"Clamp": True},
             "colorParams": {"A": [0.5, 0.5, 0.5, 1.0], "B": [1.0, 0.5, 0.25, 1.0]}},
            {"id": 13, "type": 40, "x": 0, "y": 200,
             "floatParams": {"LocX": 0.25, "LocY": -0.5, "RotZ": 90.0,
                             "ScaleX": 2.0, "ScaleY": 3.0}},
            {"id": 14, "type": 50, "x": 200, "y": 200,
             "stringParams": {"Operation": "GreaterThan"}, "boolParams": {"Clamp": True},
             "floatParams": {"Value1": 0.3, "Value2": 0.7}},
            {"id": 15, "type": 58, "x": 400, "y": 200,
             "stringParams": {"DataType": "Vector"},
             "floatParams": {"Fac": 0.4}},
            {"id": 16, "type": 13, "x": 600, "y": 200,
             "stringParams": {"UpdateFps": "15 fps"}},
            {"id": 17, "type": 1, "x": 700, "y": 0,
             "floatParams": {"Roughness": 0.28}},
            {"id": 18, "type": 0, "x": 900, "y": 50},
        ],
        "links": [
            {"FromNodeId": 10, "FromSocket": "Fac", "ToNodeId": 11, "ToSocket": "Fac"},
            {"FromNodeId": 11, "FromSocket": "Color", "ToNodeId": 12, "ToSocket": "A"},
            {"FromNodeId": 12, "FromSocket": "Result", "ToNodeId": 17, "ToSocket": "BaseColor"},
            {"FromNodeId": 13, "FromSocket": "Vector", "ToNodeId": 10, "ToSocket": "Vector"},
            {"FromNodeId": 14, "FromSocket": "Value", "ToNodeId": 17, "ToSocket": "Metallic"},
            {"FromNodeId": 15, "FromSocket": "Vector", "ToNodeId": 17, "ToSocket": "Normal"},
            {"FromNodeId": 16, "FromSocket": "Time", "ToNodeId": 17, "ToSocket": "Alpha"},
            {"FromNodeId": 17, "FromSocket": "BSDF", "ToNodeId": 18, "ToSocket": "Surface"},
        ],
    }
    assert m.iy_material(mat, graph2, root) is True
    noise = _node_of_type(mat, "ShaderNodeTexNoise")
    ramp = _node_of_type(mat, "ShaderNodeValToRGB")
    mix = _node_of_type(mat, "ShaderNodeMixRGB")
    mapping = _node_of_type(mat, "ShaderNodeMapping")
    mathn = _node_of_type(mat, "ShaderNodeMath")
    mixv = _node_of_type(mat, "ShaderNodeMix")
    time = _node_of_type(mat, "ShaderNodeBsdfPrincipled").inputs["Alpha"].links[0].from_node
    assert time.operation == "DIVIDE" and time.inputs[0].links[0].from_node.operation == "MULTIPLY_ADD"
    animation = mat.node_tree.animation_data
    assert animation.action and not animation.drivers
    assert noise.noise_type == "RIDGED_MULTIFRACTAL"
    assert ramp.color_ramp.interpolation == "CONSTANT" and len(ramp.color_ramp.elements) == 3
    assert all(abs(a - b) < 1e-6 for a, b in zip(ramp.color_ramp.elements[1].color, (0.15, 0.72, 0.85, 1.0)))
    assert mix.blend_type == "MULTIPLY" and mix.use_clamp is True
    assert abs(mapping.inputs["Location"].default_value[0] - 0.25) < 1e-6
    assert abs(mapping.inputs["Location"].default_value[1] + 0.5) < 1e-6
    assert abs(mapping.inputs["Rotation"].default_value[2] - math.pi / 2) < 1e-6
    assert abs(mapping.inputs["Scale"].default_value[0] - 2.0) < 1e-6
    assert abs(mapping.inputs["Scale"].default_value[1] - 3.0) < 1e-6
    assert mathn.operation == "GREATER_THAN" and mathn.use_clamp is True
    assert mixv.data_type == "VECTOR" and abs(_sock(mixv.inputs, "Factor_Float").default_value - 0.4) < 1e-6
    assert mapping.outputs["Vector"].links[0].to_node == noise
    assert mix.outputs["Color"].links[0].to_socket.name == "Base Color"

    # Direct Color/Float -> MaterialOutput.Surface becomes implicit Emission.
    graph3 = {
        "Nodes": [
            {"Id": 1, "Type": 12, "ColorParams": {"Color": [0.9, 0.4, 0.1, 1.0]}},
            {"Id": 2, "Type": 0},
        ],
        "Links": [
            {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 2, "ToSocket": "Surface"},
        ],
    }
    assert m.iy_material(mat, graph3, root) is True
    rgb = _node_of_type(mat, "ShaderNodeRGB")
    emit = _node_of_type(mat, "ShaderNodeEmission")
    out = _node_of_type(mat, "ShaderNodeOutputMaterial")
    assert rgb is not None and emit is not None and out is not None
    assert rgb.outputs["Color"].links[0].to_node == emit
    assert emit.outputs["Emission"].links[0].to_node == out
    assert all(abs(a - b) < 1e-6 for a, b in zip(rgb.outputs["Color"].default_value, (0.9, 0.4, 0.1, 1.0)))

    # Image texture keeps missing files as an empty image node, links intact.
    graph4 = {
        "Nodes": [
            {"Id": 1, "Type": 20, "StringParams": {"FilePath": "missing.png", "ColorSpace": "Non-Color"}},
            {"Id": 2, "Type": 1},
            {"Id": 3, "Type": 0},
        ],
        "Links": [
            {"FromNodeId": 1, "FromSocket": "Color", "ToNodeId": 2, "ToSocket": "BaseColor"},
            {"FromNodeId": 2, "FromSocket": "BSDF", "ToNodeId": 3, "ToSocket": "Surface"},
        ],
    }
    assert m.iy_material(mat, graph4, root) is True
    tex = _node_of_type(mat, "ShaderNodeTexImage")
    assert tex is not None and tex.image is None
    assert tex.outputs["Color"].links[0].to_socket.name == "Base Color"

    print("iy_material checks passed")


if __name__ == "__main__":
    main()
