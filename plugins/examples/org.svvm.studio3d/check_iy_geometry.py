"""Standalone verification for iy_geometry.py and NODES modifier parsing.

Run plain Python for parsing checks, or Blender for the full node tree path:
    blender -b --factory-startup --python-exit-code 1 -P check_iy_geometry.py
"""

import importlib.util
import json
from pathlib import Path


def _load(name):
    path = Path(__file__).resolve().parent / f"{name}.py"
    spec = importlib.util.spec_from_file_location(f"check_{name}", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _gn(node_id, node_type, floats=None, ints=None, bools=None, vecs=None, strs=None):
    return {
        "Id": node_id, "Type": node_type, "X": node_id * 40, "Y": 20,
        "FloatParams": floats or {}, "IntParams": ints or {},
        "BoolParams": bools or {}, "VectorParams": vecs or {},
        "StringParams": strs or {},
    }


def _link(a, sa, b, sb):
    return {"FromNodeId": a, "FromSocket": sa, "ToNodeId": b, "ToSocket": sb}


def _graph(nodes, links):
    return "IGN1:" + json.dumps({
        "NextNodeId": max((n["Id"] for n in nodes), default=0) + 1,
        "Nodes": nodes, "Links": links,
    })


def _check_parse(geo_mod, models_mod):
    assert geo_mod._iyg_dim({"FloatParams": {"Width": 250.0}, "IntParams": {}, "BoolParams": {},
                             "VectorParams": {}, "StringParams": {}}, "Width") == 2.5
    assert geo_mod._iyg_dim({"FloatParams": {"Width": 250.0, "UnitScale": 50.0},
                             "IntParams": {}, "BoolParams": {}, "VectorParams": {}, "StringParams": {}},
                            "Width") == 5.0
    nodes = [
        _gn(1, 200, vecs={"Size": [2.0, 4.0, 6.0]}, ints={"VerticesX": 2}),
        _gn(2, 300, vecs={"Translation": [1.0, 2.0, 3.0]}),
        _gn(3, 1),
        _gn(4, 99999),  # unknown type must be ignored
    ]
    links = [_link(1, "Mesh", 2, "Geometry"), _link(2, "Geometry", 3, "Geometry")]
    raw = _graph(nodes, links)
    parsed = geo_mod._iyg_parse(raw)
    assert parsed is not None
    parsed_nodes, parsed_links = parsed
    assert [entry[0] for entry in parsed_nodes] == [1, 2, 3]
    assert len(parsed_links) == 2
    assert geo_mod._iyg_parse({"Nodes": nodes, "Links": links}) is not None
    assert geo_mod._iyg_parse("") is None and geo_mod._iyg_parse(None) is None
    for bad in ("{broken", "[]", "IGN1:not-json"):
        try:
            geo_mod._iyg_parse(bad)
        except ValueError:
            pass
        else:
            raise AssertionError(f"malformed graph must raise: {bad!r}")
    try:
        geo_mod._iyg_parse("IGN1:" + json.dumps({
            "Nodes": [_gn(i, 103) for i in range(geo_mod._IYG_MAX_NODES + 1)],
            "Links": [],
        }))
    except ValueError:
        pass
    else:
        raise AssertionError("oversized node count must raise")
    try:
        geo_mod._iyg_parse("x" * (geo_mod._IYG_MAX_SOURCE + 1))
    except ValueError:
        pass
    else:
        raise AssertionError("oversized source must raise")

    stack = "IMOD1:" + json.dumps({"Items": [
        {"Type": 10, "Name": "Mirror"},
        {"Type": 100, "Name": "Geo", "GeometryNodesJson": raw},
        {"Type": 100, "Enabled": False, "GeometryNodesJson": raw},
        {"Type": "GeometryNodes", "Name": "Geo2", "GeometryNodesJson": raw},
        {"Type": 85, "Name": "Deform"},
    ]})
    specs = models_mod._iym_parse_modifiers(stack)
    assert [spec["type"] for spec in specs] == ["MIRROR", "NODES", "NODES", "SIMPLE_DEFORM"]
    assert specs[1] == {"type": "NODES", "graph": raw, "name": "Geo"}
    assert specs[2]["graph"] == raw and specs[2]["name"] == "Geo2"


def _cube_graph():
    return _graph([
        _gn(1, 200, vecs={"Size": [2.0, 4.0, 6.0]}, ints={"VerticesX": 2, "VerticesY": 2, "VerticesZ": 2}),
        _gn(2, 300, vecs={"Translation": [1.0, 2.0, 3.0], "Rotation": [0.0, 0.0, 0.0], "Scale": [1.0, 1.0, 1.0]}),
        _gn(3, 1),
    ], [_link(1, "Mesh", 2, "Geometry"), _link(2, "Geometry", 3, "Geometry")])


def _wave_graph():
    return _graph([
        _gn(1, 206, floats={"SizeX": 2.0, "SizeY": 2.0}, ints={"VerticesX": 4, "VerticesY": 4}),
        _gn(2, 102),
        _gn(3, 600, strs={"Op": "Multiply"}, floats={"B": 0.25}),
        _gn(4, 501, floats={"Scale": 1.5, "Distortion": 0.0}, strs={"Direction": "X", "Profile": "Sin"}),
        _gn(5, 601, floats={"FromMin": 0.0, "FromMax": 1.0, "ToMin": -0.2, "ToMax": 0.2},
            bools={"Clamp": True}),
        _gn(6, 603, floats={"X": 0.0, "Y": 0.0}),
        _gn(7, 302, bools={"Selection": True}),
        _gn(8, 305, bools={"Selection": True, "ShadeSmooth": True}),
        _gn(9, 1),
    ], [
        _link(2, "Frame", 3, "A"), _link(3, "Value", 4, "PhaseOffset"),
        _link(4, "Fac", 5, "Value"), _link(5, "Result", 6, "Z"),
        _link(1, "Mesh", 7, "Geometry"), _link(6, "Vector", 7, "Offset"),
        _link(7, "Geometry", 8, "Geometry"), _link(8, "Geometry", 9, "Geometry"),
    ])


def _instances_graph():
    return _graph([
        _gn(1, 212, ints={"Resolution": 12}, floats={"Rotations": 1.0, "StartRadius": 0.5,
                                                       "EndRadius": 1.0, "Height": 1.0}),
        _gn(2, 200, vecs={"Size": [0.1, 0.1, 0.1]}),
        _gn(3, 402, bools={"AlignRotation": False}, vecs={"Scale": [1.0, 1.0, 1.0]}),
        _gn(4, 323),
        _gn(5, 1),
    ], [
        _link(1, "Curve", 3, "Points"), _link(2, "Mesh", 3, "Instance"),
        _link(3, "Instances", 4, "Geometry"), _link(4, "Geometry", 5, "Geometry"),
    ])


def _distribute_graph():
    return _graph([
        _gn(0, 0),
        _gn(1, 400, ints={"Count": 50, "Seed": 0}),
        _gn(2, 200, vecs={"Size": [0.05, 0.05, 0.05]}),
        _gn(3, 402, bools={"AlignRotation": True, "Selection": True}),
        _gn(4, 323),
        _gn(5, 1),
    ], [
        _link(0, "Geometry", 1, "Mesh"),
        _link(1, "Points", 3, "Points"), _link(2, "Mesh", 3, "Instance"),
        _link(3, "Instances", 4, "Geometry"), _link(4, "Geometry", 5, "Geometry"),
    ])


def _torus_graph():
    return _graph([
        _gn(1, 205, ints={"MajorSegments": 12, "MinorSegments": 8},
            floats={"Radius": 1.0, "TubeRatio": 0.35}),
        _gn(2, 1),
    ], [_link(1, "Mesh", 2, "Geometry")])


def _curve_mesh_graph():
    return _graph([
        _gn(1, 211, ints={"Resolution": 10}, floats={"Radius": 1.0}),
        _gn(2, 313, floats={"Radius": 0.1}, ints={"Resolution": 6}, bools={"FillCaps": True}),
        _gn(3, 1),
    ], [_link(1, "Curve", 2, "Curve"), _link(2, "Mesh", 3, "Geometry")])


def _coverage_graph():
    types = [
        0, 1, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113,
        200, 201, 202, 203, 204, 205, 206, 207, 210, 211, 212,
        300, 301, 302, 303, 304, 305, 306, 307, 308, 309, 310, 311,
        313, 314, 315, 316, 317, 318, 319, 320, 321, 322, 323, 324,
        400, 401, 402, 500, 501, 502, 503,
        600, 601, 602, 603, 604, 605, 606, 607, 608, 609, 610,
        700, 701, 702, 703, 704, 705, 706, 707,
    ]
    nodes = []
    for index, node_type in enumerate(types, start=1):
        nodes.append(_gn(index, node_type))
    nodes.append(_gn(1000, 303, strs={"Mode": "Simple"}))
    nodes.extend([
        _gn(1001, 700, floats={"Width": 100, "Height": 100}, ints={"Sides": 5},
            strs={"Shape": "Star"}),
        _gn(1002, 701, floats={"Width": 100, "Height": 100, "Corner": 10}),
    ])
    # Keep a valid passthrough output while the rest exercise construction.
    output_id = next(i for i, n in enumerate(nodes, start=1) if n["Type"] == 1)
    input_id = next(i for i, n in enumerate(nodes, start=1) if n["Type"] == 0)
    return _graph(nodes, [_link(input_id, "Geometry", output_id, "Geometry")])


def _new_object(bpy, verts, faces):
    mesh = bpy.data.meshes.new("check_mesh")
    mesh.from_pydata(verts, [], faces)
    mesh.update()
    obj = bpy.data.objects.new("check_obj", mesh)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def _eval_mesh(bpy, obj):
    bpy.context.view_layer.update()
    depsgraph = bpy.context.evaluated_depsgraph_get()
    evaluated = obj.evaluated_get(depsgraph)
    mesh = evaluated.to_mesh()
    verts = [tuple(v.co) for v in mesh.vertices]
    result = {
        "verts": len(mesh.vertices), "polys": len(mesh.polygons), "coords": verts,
    }
    evaluated.to_mesh_clear()
    return result


def _bounds(coords):
    return ([min(c[i] for c in coords) for i in range(3)],
            [max(c[i] for c in coords) for i in range(3)])


def _check_blender(bpy, geo_mod, models_mod):
    scene = bpy.context.scene
    scene.frame_start = 0
    scene.frame_end = 20

    # Cube primitive + transform.
    obj = _new_object(bpy, [(0, 0, 0)], [])
    mod = geo_mod.iy_geometry(obj, _cube_graph())
    assert mod is not None and mod.type == "NODES"
    assert len(obj.modifiers) == 1
    data = _eval_mesh(bpy, obj)
    lo, hi = _bounds(data["coords"])
    assert data["verts"] == 8 and data["polys"] == 6
    for a, b, expected in zip(lo + hi, [0.0, 0.0, 0.0, 2.0, 4.0, 6.0],
                              [0.0, 0.0, 0.0, 2.0, 4.0, 6.0]):
        assert abs(a - b) < 1e-5, (lo, hi)

    # Time/field wave grid changes with frame.
    obj2 = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(obj2, _wave_graph())
    scene.frame_set(0)
    frame0 = _eval_mesh(bpy, obj2)
    scene.frame_set(10)
    frame10 = _eval_mesh(bpy, obj2)
    assert frame0["verts"] == 16 and frame0["polys"] == 9
    z0 = [c[2] for c in frame0["coords"]]
    z10 = [c[2] for c in frame10["coords"]]
    assert max(z0) - min(z0) > 0.05 and max(z10) - min(z10) > 0.05
    assert any(abs(a - b) > 1e-4 for a, b in zip(z0, z10))

    # Spiral instances realized into geometry.
    obj3 = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(obj3, _instances_graph())
    spiral = _eval_mesh(bpy, obj3)
    assert spiral["verts"] == 12 * 8 and spiral["polys"] == 12 * 6, spiral["verts"]

    # Distribute Count -> Density -> 50 instances aligned to surface.
    obj4 = _new_object(bpy, [(-1, -1, 0), (1, -1, 0), (1, 1, 0), (-1, 1, 0)], [(0, 1, 2, 3)])
    geo_mod.iy_geometry(obj4, _distribute_graph())
    scatter = _eval_mesh(bpy, obj4)
    assert scatter["verts"] == 50 * 8 and scatter["polys"] == 50 * 6, scatter["verts"]

    # Torus fallback (Curve Circle + profile sweep).
    obj5 = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(obj5, _torus_graph())
    torus = _eval_mesh(bpy, obj5)
    assert torus["verts"] > 0 and torus["polys"] > 0
    radius = max((x * x + y * y) ** 0.5 for x, y, _ in torus["coords"])
    assert abs(radius - 1.0) < 0.05, radius

    # Curve circle -> CurveToMesh with profile radius.
    obj6 = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(obj6, _curve_mesh_graph())
    tube = _eval_mesh(bpy, obj6)
    assert tube["verts"] > 0 and tube["polys"] > 0
    tube_radius = max((x * x + y * y) ** 0.5 for x, y, _ in tube["coords"])
    assert abs(tube_radius - 1.1) < 0.05, tube_radius

    deformed = _new_object(bpy, [(1,-1,0),(1,1,0)], [])
    geo_mod.iy_geometry(deformed, _graph([
        _gn(1,0), _gn(2,310,floats={'Angle':180},strs={'Axis':'Y','DeformMode':'Twist'}), _gn(3,1)
    ], [_link(1,'Geometry',2,'Mesh'), _link(2,'Mesh',3,'Geometry')]))
    a,b = _eval_mesh(bpy,deformed)['coords']
    assert abs(a[0]) < 1e-5 and abs(a[2]-b[2]) > 1.99
    # All allowlisted upstream node types construct a node group.
    obj7 = _new_object(bpy, [(0, 0, 0)], [])
    mod7 = geo_mod.iy_geometry(obj7, _coverage_graph())
    assert mod7 is not None and mod7.node_group is not None
    present = {node.bl_idname for node in mod7.node_group.nodes}
    required = {
        "NodeGroupInput", "NodeGroupOutput", "GeometryNodeInputSceneTime",
        "GeometryNodeInputPosition", "GeometryNodeInputNormal", "GeometryNodeInputIndex",
        "GeometryNodeMeshCube", "GeometryNodeMeshUVSphere", "GeometryNodeMeshIcoSphere",
        "GeometryNodeMeshCylinder", "GeometryNodeMeshCone", "GeometryNodeMeshGrid",
        "GeometryNodeMeshCircle", "GeometryNodeCurvePrimitiveLine",
        "GeometryNodeCurvePrimitiveCircle", "GeometryNodeCurveSpiral",
        "GeometryNodeTransform", "GeometryNodeJoinGeometry", "GeometryNodeSetPosition",
        "GeometryNodeSubdivideMesh", "GeometryNodeSubdivisionSurface",
        "GeometryNodeExtrudeMesh", "GeometryNodeSetShadeSmooth",
        "GeometryNodeFlipFaces", "GeometryNodeSetMaterialIndex", "GeometryNodeTriangulate",
        "GeometryNodeMeshBoolean", "GeometryNodeCurveToMesh", "GeometryNodeDeleteGeometry",
        "GeometryNodeScaleElements", "GeometryNodeSplitEdges", "GeometryNodeBoundBox",
        "GeometryNodeProximity", "GeometryNodeResampleCurve", "GeometryNodeSetCurveRadius",
        "GeometryNodeMergeByDistance", "GeometryNodeSeparateGeometry",
        "GeometryNodeRealizeInstances", "GeometryNodeDistributePointsOnFaces",
        "GeometryNodeMeshToPoints", "GeometryNodeInstanceOnPoints",
        "ShaderNodeTexNoise", "ShaderNodeTexWave", "ShaderNodeTexVoronoi",
        "ShaderNodeMath", "ShaderNodeMapRange", "ShaderNodeVectorMath",
        "ShaderNodeCombineXYZ", "ShaderNodeSeparateXYZ", "FunctionNodeCompare",
        "ShaderNodeValToRGB", "ShaderNodeMix", "FunctionNodeAlignEulerToVector",
        "GeometryNodeCurveStar", "GeometryNodeCurvePrimitiveQuadrilateral",
        "GeometryNodeFillCurve", "GeometryNodeCurveToPoints", "GeometryNodeFilletCurve",
        "FunctionNodeBooleanMath", "GeometryNodeSwitch",
    }
    missing = sorted(required - present)
    assert not missing, missing
    assert len(mod7.node_group.nodes) >= 70

    # Planar primitives, transforms and replicators produce visible meshes.
    planar = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(planar, _graph([
        _gn(1, "ellipse", floats={"Width": 200, "Height": 100, "UnitScale": 100}),
        _gn(2, 1),
    ], [_link(1, "Geometry", 2, "Geometry")]))
    ellipse = _eval_mesh(bpy, planar)
    assert ellipse["verts"] >= 8 and ellipse["polys"] > 0
    lo, hi = _bounds(ellipse["coords"])
    assert abs(lo[0] + 1) < 1e-4 and abs(hi[0] - 1) < 1e-4
    assert abs(lo[1] + 0.5) < 1e-4 and abs(hi[1] - 0.5) < 1e-4
    polygon = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(polygon, _graph([
        _gn(1, 700, floats={"Width": 200, "Height": 100, "UnitScale": 100},
            ints={"Sides": 4}, strs={"Shape": "Polygon"}),
        _gn(2, 1),
    ], [_link(1, "Geometry", 2, "Geometry")]))
    polygon_mesh = _eval_mesh(bpy, polygon)
    assert polygon_mesh["verts"] == 4 and polygon_mesh["polys"] == 2

    star = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(star, _graph([
        _gn(1, 700, floats={"Width": 200, "Height": 200, "Inner": 0.5, "UnitScale": 100},
            ints={"Sides": 5}, strs={"Shape": "Star"}),
        _gn(2, 1),
    ], [_link(1, "Geometry", 2, "Geometry")]))
    star_mesh = _eval_mesh(bpy, star)
    assert star_mesh["verts"] == 10 and star_mesh["polys"] > 0

    rectangle = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(rectangle, _graph([
        _gn(1, 701, floats={"Width": 200, "Height": 100, "UnitScale": 100, "Corner": 10}),
        _gn(2, 1),
    ], [_link(1, "Geometry", 2, "Geometry")]))
    rect = _eval_mesh(bpy, rectangle)
    assert rect["verts"] > 4 and rect["polys"] > 0

    radial = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(radial, _graph([
        _gn(1, 200, vecs={"Size": [0.1, 0.1, 0.1]}),
        _gn(2, 702, ints={"Count": 4}, floats={"Radius": 100, "Angle": 45, "Spin": 30,
                                                "Scale": 2, "UnitScale": 100}),
        _gn(3, 323), _gn(4, 1),
    ], [_link(1, "Mesh", 2, "Geometry"), _link(2, "Geometry", 3, "Geometry"),
        _link(3, "Geometry", 4, "Geometry")]))
    radial_mesh = _eval_mesh(bpy, radial)
    assert radial_mesh["verts"] == 32 and radial_mesh["polys"] == 24
    linked_controls = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(linked_controls, _graph([
        _gn(1, 200, vecs={"Size": [0.2, 0.1, 0.1]}),
        _gn(2, 704),
        _gn(3, 106, floats={"Value": 90}),
        _gn(4, 106, floats={"Value": 2}),
        _gn(5, 1),
    ], [_link(1, "Mesh", 2, "Geometry"), _link(3, "Value", 2, "Angle"),
        _link(4, "Value", 2, "Scale"), _link(2, "Geometry", 5, "Geometry")]))
    linked_data = _eval_mesh(bpy, linked_controls)
    linked_lo, linked_hi = _bounds(linked_data["coords"])
    assert abs(linked_hi[0] - linked_lo[0] - 0.2) < 1e-5
    assert abs(linked_hi[1] - linked_lo[1] - 0.4) < 1e-5


    grid = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(grid, _graph([
        _gn(1, 200, vecs={"Size": [0.1, 0.1, 0.1]}),
        _gn(2, 703, ints={"Columns": 3, "Rows": 2}, floats={"StepX": 100, "StepY": 100,
                                                               "UnitScale": 100, "Scale": 2}),
        _gn(3, 323), _gn(4, 1),
    ], [_link(1, "Mesh", 2, "Geometry"), _link(2, "Geometry", 3, "Geometry"),
        _link(3, "Geometry", 4, "Geometry")]))
    grid_mesh = _eval_mesh(bpy, grid)
    assert grid_mesh["verts"] == 48 and grid_mesh["polys"] == 36
    # 2D transform's scalar controls remain linkable and scene-progress easing is live.
    dynamic = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(dynamic, _graph([
        _gn(1, 200, vecs={"Size": [0.2, 0.2, 0.1]}),
        _gn(2, 704, floats={"X": 100, "Scale": 1, "UnitScale": 100}),
        _gn(3, 707),
        _gn(4, 323), _gn(5, 1),
    ], [_link(1, "Mesh", 2, "Geometry"), _link(3, "Value", 2, "Scale"),
        _link(2, "Geometry", 4, "Geometry"), _link(4, "Geometry", 5, "Geometry")]))
    scene.frame_set(10)
    eased_mid = _eval_mesh(bpy, dynamic)
    scene.frame_set(20)
    eased_end = _eval_mesh(bpy, dynamic)
    mid_width = max(c[0] for c in eased_mid["coords"]) - min(c[0] for c in eased_mid["coords"])
    end_width = max(c[0] for c in eased_end["coords"]) - min(c[0] for c in eased_end["coords"])
    assert 0.08 < mid_width < 0.12 and 0.19 < end_width < 0.21, (mid_width, end_width)

    wave_2d = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(wave_2d, _graph([
        _gn(1, 206, floats={"SizeX": 1, "SizeY": 1}, ints={"VerticesX": 2, "VerticesY": 2}),
        _gn(2, 706, floats={"Period": 1, "Delay": 0.25, "Amplitude": 0.2, "Offset": 0.1}),
        _gn(3, 603, floats={"X": 0, "Y": 0}),
        _gn(4, 302), _gn(5, 1),
    ], [_link(2, "Value", 3, "Z"), _link(1, "Mesh", 4, "Geometry"),
        _link(3, "Vector", 4, "Offset"), _link(4, "Geometry", 5, "Geometry")]))
    scene.frame_set(0)
    wave_start = _eval_mesh(bpy, wave_2d)
    scene.frame_set(12)
    wave_peak = _eval_mesh(bpy, wave_2d)
    start_z = sum(c[2] for c in wave_start["coords"]) / len(wave_start["coords"])
    peak_z = sum(c[2] for c in wave_peak["coords"]) / len(wave_peak["coords"])
    assert abs(start_z + 0.1) < 1e-4 and abs(peak_z - 0.3) < 1e-4, (start_z, peak_z)

    path_obj = _new_object(bpy, [(0, 0, 0)], [])
    geo_mod.iy_geometry(path_obj, _graph([
        _gn(1, 705, strs={"Points": "[[0,0],[100,0],[100,100]]"},
            floats={"Thickness": 10, "UnitScale": 100}),
        _gn(2, 1),
    ], [_link(1, "Geometry", 2, "Geometry")]))
    path_mesh = _eval_mesh(bpy, path_obj)
    assert path_mesh["verts"] > 0 and path_mesh["polys"] > 0

    # NODES modifier spec from iy_models feeds iy_geometry directly.
    stack = "IMOD1:" + json.dumps({"Items": [{"Type": 100, "GeometryNodesJson": _cube_graph()}]})
    spec = models_mod._iym_parse_modifiers(stack)[0]
    obj8 = _new_object(bpy, [(0, 0, 0)], [])
    mod8 = geo_mod.iy_geometry(obj8, spec["graph"])
    assert mod8 is not None and _eval_mesh(bpy, obj8)["verts"] == 8
    assert geo_mod.iy_geometry(obj8, "") is None
    assert len(obj8.modifiers) == 1


def main():
    geo_mod = _load("iy_geometry")
    models_mod = _load("iy_models")
    _check_parse(geo_mod, models_mod)
    try:
        import bpy
    except ImportError:
        bpy = None
    if bpy is not None:
        _check_blender(bpy, geo_mod, models_mod)
    print("iy_geometry checks passed" + (" (Blender)" if bpy is not None else ""))


if __name__ == "__main__":
    main()
