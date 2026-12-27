"""Iyahon GeometryNodesJson (IGN1:) -> Blender Geometry Node modifier.

Pure parsing helpers stay importable without bpy; ``iy_geometry(obj, raw)``
imports bpy lazily.  Only the explicit node allowlist below is built, and
untrusted node/link counts and source size are bounded.
"""

import json
import math


_IYG_MAX_SOURCE = 4 * 1024 * 1024
_IYG_MAX_NODES = 512
_IYG_MAX_LINKS = 4096
_IYG_DEG = math.pi / 180.0
_IYG_RAD = 180.0 / math.pi
_IYG_MISSING = object()

_IYG_TYPE_NAMES = {
    "groupinput": 0, "groupoutput": 1,
    "scenetime": 102, "position": 103, "normal": 104, "index": 105,
    "value": 106, "integer": 107, "vectorinput": 108, "randomvalue": 109,
    "objectinfo": 110, "uvmap": 111, "audioreactive": 112, "camerainfo": 113,
    "meshcube": 200, "meshuvsphere": 201, "meshicosphere": 202,
    "meshcylinder": 203, "meshcone": 204, "meshtorus": 205,
    "meshgrid": 206, "meshcircle": 207,
    "curveline": 210, "curvecircle": 211, "curvespiral": 212,
    "transformgeometry": 300, "joingeometry": 301, "setposition": 302,
    "subdividemesh": 303, "extrudemesh": 304, "setshadesmooth": 305,
    "flipfaces": 306, "setmaterialindex": 307, "triangulate": 308,
    "solidify": 309, "simpledeform": 310, "meshboolean": 311,
    "curvetomesh": 313, "deletegeometry": 314, "scaleelements": 315,
    "splitedges": 316, "boundingbox": 317, "geometryproximity": 318,
    "resamplecurve": 319, "setcurveradius": 320, "mergebydistance": 321,
    "separategeometry": 322, "realizeinstances": 323, "camerafollowcurve": 324,
    "distributepointsonfaces": 400, "meshtopoints": 401, "instanceonpoints": 402,
    "noisetexture": 500, "wavetexture": 501, "voronoitexture": 502,
    "layertexture": 503,
    "ellipse": 700, "polygon": 700, "star": 700,
    "rectangle": 701, "radialreplicator": 702, "gridreplicator": 703,
    "transform2d": 704, "path": 705, "timewave": 706, "easing": 707,
    "math": 600, "maprange": 601, "vectormath": 602, "combinexyz": 603,
    "separatexyz": 604, "compare": 605, "colorramp": 606, "mix": 607,
    "aligneulertovector": 608, "booleanmath": 609, "switch": 610,
}

# Upstream GeoNodeRegistry socket defaults.  Real serialized graphs normally
# carry these in the node parameter dictionaries; the table also makes
# hand-written/minimal graphs behave like the C# editor defaults.
_IYG_DEFAULTS = {
    106: {"Value": 1.0},
    107: {"Value": 1},
    108: {"Vector": (0.0, 0.0, 0.0)},
    109: {"Min": 0.0, "Max": 1.0, "ID": 0, "Seed": 0},
    110: {"TransformSpace": "Relative"},
    200: {"Size": (1.0, 1.0, 1.0), "VerticesX": 2, "VerticesY": 2, "VerticesZ": 2},
    201: {"Segments": 24, "Rings": 16, "Radius": 0.5},
    202: {"Radius": 0.5, "Subdivisions": 2},
    203: {"Vertices": 24, "Radius": 0.5, "Depth": 1.0},
    204: {"Vertices": 24, "Radius": 0.5, "Depth": 1.0},
    205: {"MajorSegments": 28, "MinorSegments": 14, "Radius": 0.5, "TubeRatio": 0.35},
    206: {"SizeX": 2.0, "SizeY": 2.0, "VerticesX": 16, "VerticesY": 16},
    207: {"Vertices": 24, "Radius": 0.5},
    210: {"Start": (-1.0, 0.0, 0.0), "End": (1.0, 0.0, 0.0), "Count": 10},
    211: {"Resolution": 24, "Radius": 1.0},
    212: {"Resolution": 36, "Rotations": 3.0, "StartRadius": 0.2, "EndRadius": 1.2, "Height": 1.6},
    300: {"Translation": (0.0, 0.0, 0.0), "Rotation": (0.0, 0.0, 0.0), "Scale": (1.0, 1.0, 1.0)},
    302: {"Selection": True, "Offset": (0.0, 0.0, 0.0)},
    303: {"Mode": "Catmull", "Level": 1},
    304: {"Selection": True, "OffsetScale": 0.25, "Individual": True},
    305: {"Selection": True, "ShadeSmooth": True},
    306: {"Selection": True},
    307: {"Selection": True, "MaterialIndex": 0},
    309: {"Thickness": 0.08},
    311: {"BoolOp": "Difference"},
    313: {"Radius": 0.08, "Resolution": 12, "FillCaps": True},
    314: {"Domain": "Face", "Selection": False},
    315: {"Selection": True, "Scale": 0.85},
    318: {"TargetElement": "Faces", "SourcePosition": (0.0, 0.0, 0.0)},
    319: {"Mode": "Count", "Count": 32, "Length": 0.1},
    320: {"Selection": True, "Radius": 0.08},
    321: {"Distance": 0.001},
    322: {"Domain": "Face", "Selection": True},
    324: {"Progress": 0.0},
    400: {"Count": 50, "Seed": 0},
    401: {"Mode": "Vertices", "Selection": True},
    402: {"Selection": True, "AlignRotation": True, "Rotation": (0.0, 0.0, 0.0), "Scale": (1.0, 1.0, 1.0)},
    500: {"W": 0.0, "Scale": 2.5, "Detail": 2.0},
    501: {"Direction": "X", "Profile": "Sin", "Scale": 3.0, "Distortion": 0.0, "PhaseOffset": 0.0},
    502: {"Scale": 3.0, "Randomness": 1.0},
    600: {"Op": "Add", "A": 0.0, "B": 1.0},
    601: {"Value": 0.5, "FromMin": 0.0, "FromMax": 1.0, "ToMin": 0.0, "ToMax": 1.0, "Clamp": True},
    602: {"Op": "Add", "A": (0.0, 0.0, 0.0), "B": (1.0, 1.0, 1.0), "Scale": 1.0},
    603: {"X": 0.0, "Y": 0.0, "Z": 0.0},
    604: {"Vector": (0.0, 0.0, 0.0)},
    605: {"Op": "Greater", "A": 0.0, "B": 0.0},
    606: {"Fac": 0.5, "Interpolation": "Linear", "RampStops": "0:0:0:0;1:1:1:1"},
    607: {"DataType": "Float", "Factor": 0.5, "Clamp": True,
          "A": 0.0, "B": 1.0, "VecA": (0.0, 0.0, 0.0), "VecB": (1.0, 1.0, 1.0)},
    608: {"Axis": "Y", "Vector": (0.0, 1.0, 0.0), "Factor": 1.0},
    609: {"Op": "And", "A": True, "B": True},
    610: {"DataType": "Geometry", "Switch": False,
          "FalseFloat": 0.0, "TrueFloat": 1.0, "FalseVec": (0.0, 0.0, 0.0), "TrueVec": (1.0, 1.0, 1.0)},
    700: {"Width": 1.0, "Height": 1.0, "Inner": 1.0, "Sides": 5},
    701: {"Width": 1.0, "Height": 1.0, "Corner": 0.0},
    702: {"Count": 8, "Radius": 1.0, "Angle": 0.0, "Spin": 0.0, "Scale": 1.0},
    703: {"Columns": 3, "Rows": 3, "StepX": 1.0, "StepY": 1.0, "Scale": 1.0},
    704: {"X": 0.0, "Y": 0.0, "Angle": 0.0, "Scale": 1.0},
    705: {"Points": "[[-0.5,0],[0,0.5],[0.5,0]]", "Thickness": 0.05, "Closed": False},
    706: {"Period": 1.0, "Delay": 0.0, "Amplitude": 1.0, "Offset": 0.0},
    707: {"Progress": 0.0, "X1": 0.42, "Y1": 0.0, "X2": 0.58, "Y2": 1.0, "From": 0.0, "To": 1.0},
}

_MATH_OPS = {
    "add": "ADD", "subtract": "SUBTRACT", "multiply": "MULTIPLY", "divide": "DIVIDE",
    "power": "POWER", "sine": "SINE", "cosine": "COSINE", "abs": "ABSOLUTE",
    "min": "MINIMUM", "max": "MAXIMUM", "modulo": "FLOORED_MODULO", "floor": "FLOOR",
    "round": "ROUND", "sqrt": "SQRT", "pingpong": "PINGPONG", "smoothmin": "SMOOTH_MIN",
}
_VECMATH_OPS = {
    "add": "ADD", "subtract": "SUBTRACT", "multiply": "MULTIPLY", "scale": "SCALE",
    "normalize": "NORMALIZE", "length": "LENGTH", "distance": "DISTANCE",
    "dot": "DOT_PRODUCT", "cross": "CROSS_PRODUCT", "modulo": "MODULO",
    "sine": "SINE", "cosine": "COSINE",
}
_COMPARE_OPS = {
    "greater": "GREATER_THAN", "greaterequal": "GREATER_EQUAL",
    "less": "LESS_THAN", "lessequal": "LESS_EQUAL",
    "equal": "EQUAL", "notequal": "NOT_EQUAL",
}
_BOOL_OPS = {"and": "AND", "or": "OR", "not": "NOT", "xor": "XOR", "nand": "NAND", "nor": "NOR"}

# Simple table-driven mappings.  Inputs/outputs are upstream socket names;
# alias maps an upstream name to a differently named Blender socket.
_IYG_SPEC = {
    103: {"bl": "GeometryNodeInputPosition", "in": (), "out": ("Position",)},
    104: {"bl": "GeometryNodeInputNormal", "in": (), "out": ("Normal",)},
    105: {"bl": "GeometryNodeInputIndex", "in": (), "out": ("Index",)},
    200: {"bl": "GeometryNodeMeshCube", "in": ("Size", "VerticesX", "VerticesY", "VerticesZ"), "out": ("Mesh",)},
    201: {"bl": "GeometryNodeMeshUVSphere", "in": ("Segments", "Rings", "Radius"), "out": ("Mesh",)},
    202: {"bl": "GeometryNodeMeshIcoSphere", "in": ("Radius", "Subdivisions"), "out": ("Mesh",)},
    203: {"bl": "GeometryNodeMeshCylinder", "in": ("Vertices", "Radius", "Depth"), "out": ("Mesh",)},
    204: {"bl": "GeometryNodeMeshCone", "in": ("Vertices", "Radius", "Depth"),
          "alias": {"Radius": "Radius Bottom"}, "out": ("Mesh",)},
    206: {"bl": "GeometryNodeMeshGrid", "in": ("SizeX", "SizeY", "VerticesX", "VerticesY"), "out": ("Mesh",)},
    207: {"bl": "GeometryNodeMeshCircle", "in": ("Vertices", "Radius"), "out": ("Mesh",)},
    211: {"bl": "GeometryNodeCurvePrimitiveCircle", "in": ("Resolution", "Radius"), "out": ("Curve",)},
    301: {"bl": "GeometryNodeJoinGeometry", "in": ("GeoA", "GeoB", "GeoC", "GeoD"),
          "alias": {"GeoA": "Geometry", "GeoB": "Geometry", "GeoC": "Geometry", "GeoD": "Geometry"},
          "out": ("Geometry",)},
    304: {"bl": "GeometryNodeExtrudeMesh", "in": ("Mesh", "Selection", "OffsetScale", "Individual"), "out": ("Mesh",)},
    305: {"bl": "GeometryNodeSetShadeSmooth", "in": ("Geometry", "Selection", "ShadeSmooth"), "out": ("Geometry",)},
    306: {"bl": "GeometryNodeFlipFaces", "in": ("Mesh", "Selection"), "out": ("Mesh",)},
    307: {"bl": "GeometryNodeSetMaterialIndex", "in": ("Geometry", "Selection", "MaterialIndex"), "out": ("Geometry",)},
    308: {"bl": "GeometryNodeTriangulate", "in": ("Mesh",), "out": ("Mesh",)},
    309: {"bl": "GeometryNodeExtrudeMesh", "in": ("Mesh", "Thickness"),
          "alias": {"Thickness": "Offset Scale"}, "out": ("Mesh",)},
    311: {"bl": "GeometryNodeMeshBoolean", "in": ("Mesh1", "Mesh2"), "out": ("Mesh",),
          "props": {"operation": ("BoolOp", {"difference": "DIFFERENCE", "union": "UNION", "intersect": "INTERSECT"})}},
    314: {"bl": "GeometryNodeDeleteGeometry", "in": ("Geometry", "Selection"), "out": ("Geometry",),
          "props": {"domain": ("Domain", {"face": "FACE", "point": "POINT"})}},
    315: {"bl": "GeometryNodeScaleElements", "in": ("Geometry", "Selection", "Scale"), "out": ("Geometry",)},
    316: {"bl": "GeometryNodeSplitEdges", "in": ("Mesh",), "out": ("Mesh",)},
    317: {"bl": "GeometryNodeBoundBox", "in": ("Geometry",), "out": ("BoundingBox", "Min", "Max"),
          "out_alias": {"BoundingBox": "Bounding Box"}},
    318: {"bl": "GeometryNodeProximity", "in": ("Target", "SourcePosition"), "out": ("Position", "Distance"),
          "props": {"target_element": ("TargetElement", {"faces": "FACES", "points": "POINTS"})}},
    319: {"bl": "GeometryNodeResampleCurve", "in": ("Curve", "Count", "Length", "Mode"), "out": ("Curve",)},
    320: {"bl": "GeometryNodeSetCurveRadius", "in": ("Curve", "Selection", "Radius"), "out": ("Curve",)},
    321: {"bl": "GeometryNodeMergeByDistance", "in": ("Geometry", "Distance"), "out": ("Geometry",)},
    322: {"bl": "GeometryNodeSeparateGeometry", "in": ("Geometry", "Selection"),
          "out": ("Selection", "Inverted"),
          "props": {"domain": ("Domain", {"face": "FACE", "point": "POINT"})}},
    323: {"bl": "GeometryNodeRealizeInstances", "in": ("Geometry",), "out": ("Geometry",)},
    401: {"bl": "GeometryNodeMeshToPoints", "in": ("Mesh", "Selection"), "out": ("Points",),
          "props": {"mode": ("Mode", {"vertices": "VERTICES", "faces": "FACES"})}},
    601: {"bl": "ShaderNodeMapRange", "in": ("Value", "FromMin", "FromMax", "ToMin", "ToMax"),
          "out": ("Result",), "props": {"clamp": ("Clamp", None)}},
    603: {"bl": "ShaderNodeCombineXYZ", "in": ("X", "Y", "Z"), "out": ("Vector",)},
    604: {"bl": "ShaderNodeSeparateXYZ", "in": ("Vector",), "out": ("X", "Y", "Z")},
    605: {"bl": "FunctionNodeCompare", "in": ("A", "B"), "out": ("Result",),
          "props": {"operation": ("Op", _COMPARE_OPS)}},
    608: {"bl": "FunctionNodeAlignEulerToVector", "in": ("Vector", "Factor"), "out": ("Rotation",),
          "props": {"axis": ("Axis", {"x": "X", "y": "Y", "z": "Z"})}},
    609: {"bl": "FunctionNodeBooleanMath", "in": ("A", "B"),
          "alias": {"A": "Boolean", "B": "Boolean_001"}, "out": ("Boolean",),
          "props": {"operation": ("Op", _BOOL_OPS)}},
}

_IYG_SPECIAL = {
    0: "_n_group_input", 1: "_n_group_output",
    102: "_n_scene_time", 106: "_n_value", 107: "_n_integer",
    108: "_n_vector_input", 109: "_n_random_value", 110: "_n_object_info",
    111: "_n_uv_map", 112: "_n_audio_reactive", 113: "_n_camera_info",
    205: "_n_mesh_torus", 210: "_n_curve_line", 212: "_n_curve_spiral",
    300: "_n_transform_geometry", 302: "_n_set_position",
    303: "_n_subdivide_mesh", 310: "_n_simple_deform",
    313: "_n_curve_to_mesh", 324: "_n_camera_follow_curve",
    400: "_n_distribute_points", 402: "_n_instance_on_points",
    500: "_n_noise_texture", 501: "_n_wave_texture",
    502: "_n_voronoi_texture", 503: "_n_layer_texture",
    700: "_n_planar_primitive", 701: "_n_rectangle",
    702: "_n_radial_replicator", 703: "_n_grid_replicator",
    704: "_n_transform_2d", 705: "_n_path", 706: "_n_time_wave", 707: "_n_easing",
    600: "_n_math", 602: "_n_vector_math",
    606: "_n_color_ramp", 607: "_n_mix", 610: "_n_switch",
}


def _iyg_norm(value):
    return "".join(ch for ch in str(value).lower() if ch.isalnum())


def _iyg_ci_get(mapping, key):
    if not isinstance(mapping, dict):
        return None
    if key in mapping:
        return mapping[key]
    target = _iyg_norm(key)
    for candidate, value in mapping.items():
        if _iyg_norm(candidate) == target:
            return value
    return None


def _iyg_int(value, default=None):
    if isinstance(value, bool):
        return default
    if isinstance(value, int):
        return value
    if isinstance(value, float):
        return int(round(value)) if math.isfinite(value) else default
    if isinstance(value, str):
        try:
            number = float(value.strip())
        except ValueError:
            return default
        return int(round(number)) if math.isfinite(number) else default
    return default


def _iyg_num(value, default=0.0):
    if isinstance(value, bool):
        return float(default)
    try:
        number = float(value)
    except (TypeError, ValueError):
        return float(default)
    return number if math.isfinite(number) else float(default)


def _iyg_dim(data, name, default=0.0):
    scale = _iyg_num(_iyg_param(data, "UnitScale", 100.0), 100.0)
    return _iyg_num(_iyg_param(data, name, default), default) / max(abs(scale), 1e-12)


def _iyg_bool(value, default=False):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return value != 0
    if isinstance(value, str):
        text = value.strip().lower()
        if text in ("true", "1", "yes", "on"):
            return True
        if text in ("false", "0", "no", "off", ""):
            return False
    return default


def _iyg_vec3(value, default=(0.0, 0.0, 0.0)):
    if isinstance(value, (list, tuple)) and len(value) >= 3:
        return tuple(_iyg_num(value[i], default[i]) for i in range(3))
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        number = _iyg_num(value, 0.0)
        return (number, number, number)
    return tuple(default)


def _iyg_vec4(value, default=(0.0, 0.0, 0.0, 1.0)):
    if isinstance(value, (list, tuple)) and len(value) >= 4:
        return tuple(_iyg_num(value[i], default[i]) for i in range(4))
    if isinstance(value, (list, tuple)) and len(value) == 3:
        return tuple(_iyg_num(value[i], default[i]) for i in range(3)) + (1.0,)
    return tuple(default)


def _iyg_param(data, name, default=_IYG_MISSING):
    target = _iyg_norm(name)
    for key in ("FloatParams", "IntParams", "BoolParams", "VectorParams", "StringParams"):
        params = _iyg_ci_get(data, key)
        if not isinstance(params, dict):
            continue
        for candidate, value in params.items():
            if _iyg_norm(candidate) == target:
                return value
    if default is _IYG_MISSING:
        return None
    return default


def _iyg_node_type(value):
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        number = _iyg_int(value)
        return number if number in _IYG_TYPE_NAMES.values() else None
    if isinstance(value, str):
        text = value.strip()
        if text.lstrip("-").isdigit():
            number = int(text)
            return number if number in _IYG_TYPE_NAMES.values() else None
        return _IYG_TYPE_NAMES.get(_iyg_norm(text))
    return None


def _iyg_parse(raw):
    if raw is None:
        return None
    if isinstance(raw, str):
        if len(raw) > _IYG_MAX_SOURCE:
            raise ValueError("GeometryNodesJson exceeds source size limit")
        text = raw.strip()
        if not text:
            return None
        if text.startswith("IGN1:"):
            text = text[5:]
        try:
            data = json.loads(text)
        except (ValueError, TypeError) as exc:
            raise ValueError(f"GeometryNodesJson: {exc}") from exc
    elif isinstance(raw, dict):
        data = raw
    else:
        raise ValueError("GeometryNodesJson must be a JSON string or object")
    if not isinstance(data, dict):
        raise ValueError("GeometryNodesJson must contain an object")
    raw_nodes = _iyg_ci_get(data, "Nodes")
    if not isinstance(raw_nodes, list) or not raw_nodes:
        return None
    if len(raw_nodes) > _IYG_MAX_NODES:
        raise ValueError("GeometryNodesJson exceeds node count limit")
    raw_links = _iyg_ci_get(data, "Links")
    if not isinstance(raw_links, list):
        raw_links = []
    if len(raw_links) > _IYG_MAX_LINKS:
        raise ValueError("GeometryNodesJson exceeds link count limit")

    nodes = []
    node_ids = set()
    for entry in raw_nodes:
        if not isinstance(entry, dict):
            continue
        node_id = _iyg_int(_iyg_ci_get(entry, "Id"))
        node_type = _iyg_node_type(_iyg_ci_get(entry, "Type"))
        if node_id is None or node_type is None or node_id in node_ids:
            continue
        node_ids.add(node_id)
        nodes.append((node_id, node_type, entry))

    links = []
    seen_targets = set()
    for entry in raw_links:
        if not isinstance(entry, dict):
            continue
        from_id = _iyg_int(_iyg_ci_get(entry, "FromNodeId"))
        to_id = _iyg_int(_iyg_ci_get(entry, "ToNodeId"))
        from_socket = _iyg_ci_get(entry, "FromSocket")
        to_socket = _iyg_ci_get(entry, "ToSocket")
        if (from_id is None or to_id is None or from_id == to_id
                or not isinstance(from_socket, str) or not isinstance(to_socket, str)):
            continue
        if from_id not in node_ids or to_id not in node_ids:
            continue
        key = (to_id, to_socket)
        if key in seen_targets:
            continue
        seen_targets.add(key)
        links.append((from_id, from_socket, to_id, to_socket))
    return nodes, links


def _iyg_find_socket(sockets, name):
    if not isinstance(name, str):
        return None
    for sock in sockets:
        if sock.identifier == name:
            return sock
    for sock in sockets:
        if sock.name == name:
            return sock
    target = _iyg_norm(name)
    for sock in sockets:
        if _iyg_norm(sock.identifier) == target or _iyg_norm(sock.name) == target:
            return sock
    return None


def _iyg_as_list(value):
    if value is None:
        return []
    if isinstance(value, (list, tuple)):
        return list(value)
    return [value]


def _iyg_map_enum(value, mapping):
    if value is None:
        return None
    text = str(value).strip()
    if not text:
        return None
    target = _iyg_norm(text)
    for key, mapped in (mapping or {}).items():
        if _iyg_norm(key) == target:
            return mapped
    if mapping and text.upper() in mapping.values():
        return text.upper()
    return text


def _iyg_set_prop(node, prop, value):
    if value is None or not hasattr(node, prop):
        return
    try:
        setattr(node, prop, value)
    except (TypeError, ValueError, AttributeError):
        pass


def _iyg_set_default(sock, value):
    kind = getattr(sock, "type", None)
    if kind == "VALUE":
        sock.default_value = _iyg_num(value, 0.0)
    elif kind == "INT":
        sock.default_value = _iyg_int(value, 0) or 0
    elif kind == "BOOLEAN":
        sock.default_value = _iyg_bool(value, False)
    elif kind == "VECTOR":
        sock.default_value = _iyg_vec3(value)
    elif kind == "RGBA":
        sock.default_value = _iyg_vec4(value)
    elif kind == "ROTATION":
        sock.default_value = _iyg_vec3(value)
    elif kind in ("STRING", "MENU"):
        sock.default_value = str(value)


def _iyg_parse_ramp(text):
    stops = []
    if isinstance(text, str) and text.strip():
        for item in text.split(";"):
            parts = item.split(":")
            try:
                if len(parts) >= 4:
                    p = _iyg_num(parts[0], 0.0)
                    r = _iyg_num(parts[1], 0.0)
                    g = _iyg_num(parts[2], 0.0)
                    b = _iyg_num(parts[3], 0.0)
                    stops.append((min(1.0, max(0.0, p)), min(1.0, max(0.0, r)),
                                  min(1.0, max(0.0, g)), min(1.0, max(0.0, b))))
                elif len(parts) >= 2:
                    p = _iyg_num(parts[0], 0.0)
                    v = min(1.0, max(0.0, _iyg_num(parts[1], 0.0)))
                    stops.append((min(1.0, max(0.0, p)), v, v, v))
            except (TypeError, ValueError):
                continue
    if not stops:
        stops = [(0.0, 0.0, 0.0, 0.0), (1.0, 1.0, 1.0, 1.0)]
    stops.sort(key=lambda stop: stop[0])
    return stops


def _iyg_apply_ramp(ramp, stops):
    try:
        elements = ramp.elements
        while len(elements) > 1:
            elements.remove(elements[-1])
        elements[0].position = stops[0][0]
        elements[0].color = (stops[0][1], stops[0][2], stops[0][3], 1.0)
        for position, r, g, b in stops[1:]:
            element = elements.new(position)
            element.color = (r, g, b, 1.0)
    except Exception:
        pass


class _IYG_Builder:
    def __init__(self, bpy, node_group, nodes, links):
        self.bpy = bpy
        self.ng = node_group
        self.nodes = nodes
        self.links = links
        self.maps = {}
        self.incoming = {}
        for from_id, from_socket, to_id, to_socket in links:
            self.incoming.setdefault((to_id, to_socket), (from_id, from_socket))
        self.deferred = []
        self.group_input = None
        self.group_output = None
        try:
            self.scene = bpy.context.scene
        except Exception:
            self.scene = None

    def _new(self, bl_id):
        return self.ng.nodes.new(bl_id)

    def _ensure_group_input(self):
        if self.group_input is None:
            self.group_input = self._new("NodeGroupInput")
        return self.group_input

    def _ensure_group_output(self):
        if self.group_output is None:
            self.group_output = self._new("NodeGroupOutput")
        return self.group_output

    def _apply_defaults(self, node_type, data, info):
        defaults = _IYG_DEFAULTS.get(node_type, {})
        no_default = info.get("no_default") or set()
        for name, target in info.get("inputs", {}).items():
            if name in no_default or (self._nid, name) in self.incoming:
                continue
            if name not in defaults:
                continue
            value = _iyg_param(data, name, defaults[name])
            for sock in _iyg_as_list(target):
                if sock is not None:
                    _iyg_set_default(sock, value)

    def _make_simple(self, node_id, node_type, data):
        spec = _IYG_SPEC[node_type]
        node = self._new(spec["bl"])
        in_alias = spec.get("alias", {})
        out_alias = spec.get("out_alias", {})
        for prop, (param_name, mapping) in spec.get("props", {}).items():
            default = _IYG_DEFAULTS.get(node_type, {}).get(param_name)
            raw = _iyg_param(data, param_name, default)
            if mapping is None:
                value = _iyg_bool(raw, False)
            else:
                value = _iyg_map_enum(raw, mapping)
            _iyg_set_prop(node, prop, value)
        inputs = {}
        for name in spec.get("in", ()):
            inputs[name] = _iyg_find_socket(node.inputs, in_alias.get(name, name))
        outputs = {}
        for name in spec.get("out", ()):
            outputs[name] = _iyg_find_socket(node.outputs, out_alias.get(name, name))
        info = {"node": node, "inputs": inputs, "outputs": outputs,
                "no_default": set(spec.get("no_default", ()))}
        self._apply_defaults(node_type, data, info)
        return info

    def _make_node(self, node_id, node_type, data):
        self._nid = node_id
        if node_type in _IYG_SPEC:
            return self._make_simple(node_id, node_type, data)
        method = _IYG_SPECIAL.get(node_type)
        if method is None:
            return None
        return getattr(self, method)(node_id, data)

    def build(self):
        for node_id, node_type, data in self.nodes:
            if node_id in self.maps:
                continue
            info = self._make_node(node_id, node_type, data)
            if info is not None:
                self.maps[node_id] = info
        if self.group_output is None:
            self._ensure_group_output()
        for callback in self.deferred:
            callback()
        for from_id, from_socket, to_id, to_socket in self.links:
            source_map = self.maps.get(from_id)
            target_map = self.maps.get(to_id)
            if source_map is None or target_map is None:
                continue
            source = _iyg_find_socket_from_map(source_map.get("outputs", {}), from_socket)
            targets = _iyg_find_input_from_map(target_map.get("inputs", {}), to_socket)
            if source is None or targets is None:
                continue
            for target in _iyg_as_list(targets):
                if target is None:
                    continue
                try:
                    self.ng.links.new(source, target)
                except (RuntimeError, TypeError):
                    pass
        out_socket = _iyg_find_socket(self.group_output.inputs, "Geometry")
        if out_socket is not None and not out_socket.is_linked:
            group_input = self._ensure_group_input()
            in_socket = _iyg_find_socket(group_input.outputs, "Geometry")
            if in_socket is not None:
                try:
                    self.ng.links.new(in_socket, out_socket)
                except (RuntimeError, TypeError):
                    pass

    # ── Input / output ──
    def _n_group_input(self, node_id, data):
        node = self._ensure_group_input()
        return {"node": node, "inputs": {}, "outputs": {
            "Geometry": _iyg_find_socket(node.outputs, "Geometry")}}

    def _n_group_output(self, node_id, data):
        node = self._ensure_group_output()
        return {"node": node, "inputs": {
            "Geometry": _iyg_find_socket(node.inputs, "Geometry")}, "outputs": {}}

    def _n_scene_time(self, node_id, data):
        node = self._new("GeometryNodeInputSceneTime")
        frame = _iyg_find_socket(node.outputs, "Frame")
        seconds = _iyg_find_socket(node.outputs, "Seconds")
        divisor = 1.0
        frame_start = 0.0
        if self.scene is not None:
            try:
                frame_start = float(self.scene.frame_start)
                divisor = max(1.0, float(self.scene.frame_end) - frame_start)
            except (TypeError, ValueError, AttributeError):
                frame_start = 0.0
                divisor = 1.0
        offset = self._new("ShaderNodeMath")
        _iyg_set_prop(offset, "operation", "SUBTRACT")
        offset.inputs[1].default_value = frame_start
        divide = self._new("ShaderNodeMath")
        _iyg_set_prop(divide, "operation", "DIVIDE")
        divide.inputs[1].default_value = divisor
        if frame is not None:
            self.ng.links.new(frame, offset.inputs[0])
        self.ng.links.new(offset.outputs[0], divide.inputs[0])
        return {"node": node, "inputs": {}, "outputs": {
            "Seconds": seconds, "Frame": frame, "Progress": divide.outputs[0]}}

    def _n_uv_map(self, node_id, data):
        node = self._new("GeometryNodeInputNamedAttribute")
        _iyg_set_prop(node, "data_type", "FLOAT_VECTOR")
        name = _iyg_find_socket(node.inputs, "Name")
        if name is not None:
            name.default_value = "UVMap"
        return {"node": node, "inputs": {}, "outputs": {
            "UV": _iyg_find_socket(node.outputs, "Attribute")}}

    def _n_value(self, node_id, data):
        node = self._new("ShaderNodeMath")
        _iyg_set_prop(node, "operation", "ADD")
        node.inputs[1].default_value = 0.0
        info = {"node": node, "inputs": {"Value": node.inputs[0]},
                "outputs": {"Value": node.outputs[0]}}
        self._apply_defaults(106, data, info)
        return info

    def _n_integer(self, node_id, data):
        node = self._new("FunctionNodeIntegerMath")
        _iyg_set_prop(node, "operation", "ADD")
        node.inputs[1].default_value = 0
        info = {"node": node, "inputs": {"Value": node.inputs[0]},
                "outputs": {"Value": node.outputs[0]}}
        self._apply_defaults(107, data, info)
        return info

    def _n_vector_input(self, node_id, data):
        node = self._new("ShaderNodeVectorMath")
        _iyg_set_prop(node, "operation", "ADD")
        node.inputs[1].default_value = (0.0, 0.0, 0.0)
        info = {"node": node, "inputs": {"Vector": node.inputs[0]},
                "outputs": {"Vector": node.outputs[0]}}
        self._apply_defaults(108, data, info)
        return info

    def _n_random_value(self, node_id, data):
        float_node = self._new("FunctionNodeRandomValue")
        _iyg_set_prop(float_node, "data_type", "FLOAT")
        vector_node = self._new("FunctionNodeRandomValue")
        _iyg_set_prop(vector_node, "data_type", "FLOAT_VECTOR")
        min_combine = self._new("ShaderNodeCombineXYZ")
        max_combine = self._new("ShaderNodeCombineXYZ")
        vector_min = _iyg_find_socket(vector_node.inputs, "Min")
        vector_max = _iyg_find_socket(vector_node.inputs, "Max")
        if vector_min is not None:
            self.ng.links.new(min_combine.outputs[0], vector_min)
        if vector_max is not None:
            self.ng.links.new(max_combine.outputs[0], vector_max)
        inputs = {
            "Min": [_iyg_find_socket(float_node.inputs, "Min"),
                    _iyg_find_socket(min_combine.inputs, "X"),
                    _iyg_find_socket(min_combine.inputs, "Y"),
                    _iyg_find_socket(min_combine.inputs, "Z")],
            "Max": [_iyg_find_socket(float_node.inputs, "Max"),
                    _iyg_find_socket(max_combine.inputs, "X"),
                    _iyg_find_socket(max_combine.inputs, "Y"),
                    _iyg_find_socket(max_combine.inputs, "Z")],
            "ID": [_iyg_find_socket(float_node.inputs, "ID"),
                   _iyg_find_socket(vector_node.inputs, "ID")],
            "Seed": [_iyg_find_socket(float_node.inputs, "Seed"),
                     _iyg_find_socket(vector_node.inputs, "Seed")],
        }
        outputs = {
            "Value": _iyg_find_socket(float_node.outputs, "Value"),
            "Vector": _iyg_find_socket(vector_node.outputs, "Value"),
        }
        info = {"node": float_node, "inputs": inputs, "outputs": outputs}
        self._apply_defaults(109, data, info)
        return info

    def _n_object_info(self, node_id, data):
        node = self._new("GeometryNodeObjectInfo")
        node['iy_layer'] = int(_iyg_param(data,'Layer',0))
        space = _iyg_param(data, "TransformSpace", "Relative")
        _iyg_set_prop(node, "transform_space",
                      _iyg_map_enum(space, {"relative": "RELATIVE", "original": "ORIGINAL"}))
        rotation = _iyg_find_socket(node.outputs, "Rotation")
        rotation_to_euler = self._new("FunctionNodeRotationToEuler")
        if rotation is not None:
            self.ng.links.new(rotation, rotation_to_euler.inputs[0])
        to_degrees = self._new("ShaderNodeVectorMath")
        _iyg_set_prop(to_degrees, "operation", "MULTIPLY")
        to_degrees.inputs[1].default_value = (_IYG_RAD, _IYG_RAD, _IYG_RAD)
        self.ng.links.new(rotation_to_euler.outputs[0], to_degrees.inputs[0])
        return {"node": node, "inputs": {}, "outputs": {
            "Geometry": _iyg_find_socket(node.outputs, "Geometry"),
            "Location": _iyg_find_socket(node.outputs, "Location"),
            "Rotation": to_degrees.outputs[0],
            "Scale": _iyg_find_socket(node.outputs, "Scale"),
        }}

    def _n_audio_reactive(self, node_id, data):
        gain = self._new("ShaderNodeValue")
        gain.outputs[0].default_value = float(_iyg_param(data,'Gain',1.5))
        outputs = {}
        inputs = []
        for key in ('Level','Peak','Bass','Mid','Treble','BandValue','Wave'):
            if not any(src == node_id and name == key for src,name,_,_ in self.links):
                continue
            value = self._new('ShaderNodeValue')
            value['iy_audio'] = key
            value['iy_pos'] = min(1.,max(0.,float(_iyg_param(data,'WavePos' if key=='Wave' else 'Band',.5 if key=='Wave' else .2))))
            product = self._new('ShaderNodeMath')
            product.operation = 'MULTIPLY'
            product.use_clamp = key != 'Wave'
            self.ng.links.new(value.outputs[0],product.inputs[0])
            self.ng.links.new(gain.outputs[0],product.inputs[1])
            inputs.append(product.inputs[1])
            outputs[key] = product.outputs[0]
        return dict(node=gain,inputs={'Gain':inputs},outputs=outputs)

    def _n_camera_info(self, node_id, data):
        node = self._new('GeometryNodeObjectInfo')
        node['iy_camera'] = True
        node.transform_space = str(_iyg_param(data,'TransformSpace','Relative')).upper()
        distance = self._new('ShaderNodeVectorMath')
        distance.operation = 'LENGTH'
        self.ng.links.new(node.outputs['Location'],distance.inputs[0])
        outputs = dict(Position=node.outputs['Location'], Distance=distance.outputs['Value'])
        for name,axis in [('Right',(1,0,0)),('Up',(0,1,0)),('Forward',(0,0,-1))]:
            rotate = self._new('FunctionNodeRotateVector')
            rotate.inputs['Vector'].default_value = axis
            self.ng.links.new(node.outputs['Rotation'],rotate.inputs['Rotation'])
            outputs[name] = rotate.outputs[0]
        return dict(node=node,inputs={},outputs=outputs)

    def _n_layer_texture(self, node_id, data):
        node = self._new('GeometryNodeImageTexture')
        node['iy_layer'] = int(_iyg_param(data,'Layer',0))
        node.extension = 'REPEAT' if _iyg_param(data,'ExtendMode')=='Repeat' else 'EXTEND'
        transform = self._new('ShaderNodeVectorMath')
        transform.operation = 'MULTIPLY_ADD'
        transform.inputs[1].default_value = (float(_iyg_param(data,'Scale',1)),)*3
        transform.inputs[2].default_value = (float(_iyg_param(data,'OffsetX',0)),float(_iyg_param(data,'OffsetY',0)),0)
        mode = _iyg_param(data,'CoordMode','UV')
        if mode == 'UV':
            vector = self._n_uv_map(node_id,data)['outputs']['UV']
        else:
            vector = self._new('GeometryNodeInputPosition').outputs[0]
            if mode == 'XZ':
                rotate = self._new('ShaderNodeVectorRotate')
                rotate.rotation_type = 'X_AXIS'
                rotate.inputs['Angle'].default_value = -math.pi/2
                self.ng.links.new(vector,rotate.inputs['Vector'])
                vector = rotate.outputs[0]
        self.ng.links.new(vector,transform.inputs[0])
        self.ng.links.new(transform.outputs[0],node.inputs['Vector'])
        lum = self._new('ShaderNodeMath')
        lum.operation = 'ADD'
        lum.inputs[1].default_value = 0
        self.ng.links.new(node.outputs['Color'],lum.inputs[0])
        return dict(node=node,inputs={'Vector':transform.inputs[0],'Scale':transform.inputs[1]},
                    outputs=dict(Value=lum.outputs[0],Color=node.outputs['Color'],Alpha=node.outputs['Alpha']))

    # ── Primitives / curves ──
    def _n_curve_line(self, node_id, data):
        line = self._new("GeometryNodeCurvePrimitiveLine")
        resample = self._new("GeometryNodeResampleCurve")
        mode = _iyg_find_socket(resample.inputs, "Mode")
        if mode is not None:
            mode.default_value = "Count"
        self.ng.links.new(line.outputs[0], resample.inputs[0])
        info = {"node": resample, "inputs": {
            "Start": _iyg_find_socket(line.inputs, "Start"),
            "End": _iyg_find_socket(line.inputs, "End"),
            "Count": _iyg_find_socket(resample.inputs, "Count"),
        }, "outputs": {"Curve": _iyg_find_socket(resample.outputs, "Curve")}}
        self._apply_defaults(210, data, info)
        return info

    def _n_curve_spiral(self, node_id, data):
        spiral = self._new("GeometryNodeCurveSpiral")
        resample = self._new("GeometryNodeResampleCurve")
        mode = _iyg_find_socket(resample.inputs, "Mode")
        if mode is not None:
            mode.default_value = "Count"
        self.ng.links.new(spiral.outputs[0], resample.inputs[0])
        info = {"node": resample, "inputs": {
            "Resolution": [_iyg_find_socket(spiral.inputs, "Resolution"),
                           _iyg_find_socket(resample.inputs, "Count")],
            "Rotations": _iyg_find_socket(spiral.inputs, "Rotations"),
            "StartRadius": _iyg_find_socket(spiral.inputs, "Start Radius"),
            "EndRadius": _iyg_find_socket(spiral.inputs, "End Radius"),
            "Height": _iyg_find_socket(spiral.inputs, "Height"),
        }, "outputs": {"Curve": _iyg_find_socket(resample.outputs, "Curve")}}
        self._apply_defaults(212, data, info)
        return info

    def _n_mesh_torus(self, node_id, data):
        major = self._new("GeometryNodeCurvePrimitiveCircle")
        profile = self._new("GeometryNodeCurvePrimitiveCircle")
        curve_to_mesh = self._new("GeometryNodeCurveToMesh")
        profile.inputs["Radius"].default_value = 1.0
        # majorR = Radius / (1 + TubeRatio), minorR = majorR * TubeRatio
        denominator = self._new("ShaderNodeMath")
        _iyg_set_prop(denominator, "operation", "ADD")
        denominator.inputs[0].default_value = 1.0
        major_radius = self._new("ShaderNodeMath")
        _iyg_set_prop(major_radius, "operation", "DIVIDE")
        minor_radius = self._new("ShaderNodeMath")
        _iyg_set_prop(minor_radius, "operation", "MULTIPLY")
        self.ng.links.new(denominator.outputs[0], major_radius.inputs[1])
        self.ng.links.new(major_radius.outputs[0], minor_radius.inputs[0])
        major_radius_sock = _iyg_find_socket(major.inputs, "Radius")
        profile_radius_sock = _iyg_find_socket(profile.inputs, "Radius")
        if major_radius_sock is not None:
            self.ng.links.new(major_radius.outputs[0], major_radius_sock)
        if profile_radius_sock is not None:
            self.ng.links.new(minor_radius.outputs[0], profile_radius_sock)
        self.ng.links.new(major.outputs[0], curve_to_mesh.inputs[0])
        self.ng.links.new(profile.outputs[0], _iyg_find_socket(curve_to_mesh.inputs, "Profile Curve"))
        info = {"node": curve_to_mesh, "inputs": {
            "MajorSegments": _iyg_find_socket(major.inputs, "Resolution"),
            "MinorSegments": _iyg_find_socket(profile.inputs, "Resolution"),
            "Radius": major_radius.inputs[0],
            "TubeRatio": [denominator.inputs[1], minor_radius.inputs[1]],
        }, "outputs": {"Mesh": _iyg_find_socket(curve_to_mesh.outputs, "Mesh")}}
        self._apply_defaults(205, data, info)
        return info

    # ── Geometry ops ──
    def _n_transform_geometry(self, node_id, data):
        node = self._new("GeometryNodeTransform")
        rotation = _iyg_find_socket(node.inputs, "Rotation")
        inputs = {
            "Geometry": _iyg_find_socket(node.inputs, "Geometry"),
            "Translation": _iyg_find_socket(node.inputs, "Translation"),
            "Scale": _iyg_find_socket(node.inputs, "Scale"),
        }
        no_default = {"Rotation"}
        if (node_id, "Rotation") in self.incoming:
            multiply = self._new("ShaderNodeVectorMath")
            _iyg_set_prop(multiply, "operation", "MULTIPLY")
            multiply.inputs[1].default_value = (_IYG_DEG, _IYG_DEG, _IYG_DEG)
            euler_to_rotation = self._new("FunctionNodeEulerToRotation")
            self.ng.links.new(multiply.outputs[0], euler_to_rotation.inputs[0])
            if rotation is not None:
                self.ng.links.new(euler_to_rotation.outputs[0], rotation)
            inputs["Rotation"] = multiply.inputs[0]
        else:
            value = _iyg_vec3(_iyg_param(data, "Rotation", (0.0, 0.0, 0.0)))
            if rotation is not None:
                rotation.default_value = tuple(x * _IYG_DEG for x in value)
            inputs["Rotation"] = rotation
        info = {"node": node, "inputs": inputs,
                "outputs": {"Geometry": _iyg_find_socket(node.outputs, "Geometry")},
                "no_default": no_default}
        self._apply_defaults(300, data, info)
        return info

    def _n_set_position(self, node_id, data):
        node = self._new("GeometryNodeSetPosition")
        info = {"node": node, "inputs": {
            "Geometry": _iyg_find_socket(node.inputs, "Geometry"),
            "Selection": _iyg_find_socket(node.inputs, "Selection"),
            "Position": _iyg_find_socket(node.inputs, "Position"),
            "Offset": _iyg_find_socket(node.inputs, "Offset"),
        }, "outputs": {"Geometry": _iyg_find_socket(node.outputs, "Geometry")},
            "no_default": {"Position"}}
        self._apply_defaults(302, data, info)
        return info

    def _n_subdivide_mesh(self, node_id, data):
        mode = str(_iyg_param(data, "Mode", "Catmull")).strip().lower()
        bl_id = "GeometryNodeSubdivideMesh" if mode == "simple" else "GeometryNodeSubdivisionSurface"
        node = self._new(bl_id)
        info = {"node": node, "inputs": {
            "Mesh": _iyg_find_socket(node.inputs, "Mesh"),
            "Level": _iyg_find_socket(node.inputs, "Level"),
        }, "outputs": {"Mesh": _iyg_find_socket(node.outputs, "Mesh")}}
        self._apply_defaults(303, data, info)
        return info

    def _n_simple_deform(self, node_id, data):
        link = self.ng.links.new
        def op(kind,*args):
            node = self._new('ShaderNodeMath')
            node.operation = kind
            for socket,arg in zip(node.inputs,args):
                if isinstance(arg,(int,float)):
                    socket.default_value = arg
                else:
                    link(arg,socket)
            return node.outputs[0]
        def xyz(vector):
            node = self._new('ShaderNodeSeparateXYZ')
            link(vector,node.inputs[0])
            return list(node.outputs)
        result = self._new('GeometryNodeSetPosition')
        bounds = self._new('GeometryNodeBoundBox')
        xyz_out = self._new('ShaderNodeCombineXYZ')
        coords = xyz(self._new('GeometryNodeInputPosition').outputs[0])
        lo,hi = xyz(bounds.outputs['Min']),xyz(bounds.outputs['Max'])
        mode = _iyg_param(data,'DeformMode','Twist')
        axis = 'XYZ'.index(_iyg_param(data,'Axis','Y'))
        u,v = (axis+1)%3,(axis+2)%3
        along = u if mode=='Bend' else axis
        mid = op('MULTIPLY',.5,op('ADD',lo[along],hi[along]))
        span = op('MAXIMUM',.000001,op('SUBTRACT',hi[along],lo[along]))
        delta = op('SUBTRACT',coords[along],mid)
        factor = self._new('ShaderNodeMath')
        factor.operation = 'RADIANS'
        factor.inputs[0].default_value = float(_iyg_param(data,'Angle',45))
        rad = factor.outputs[0]
        t = op('DIVIDE',delta,span)
        if mode in ('Taper','Stretch'):
            x = op('MULTIPLY',2,t)
            if mode == 'Stretch':
                coords[axis] = op('ADD',coords[axis],op('MULTIPLY',delta,rad))
                x = op('SUBTRACT',op('MULTIPLY',x,x),1)
            scale = op('ADD',1,op('MULTIPLY',rad,x))
            if mode == 'Stretch':
                scale = op('MAXIMUM',.01,scale)
            for i in (u,v):
                coords[i] = op('MULTIPLY',coords[i],scale)
        else:
            theta = op('MULTIPLY',rad,t)
            sin,cos = op('SINE',theta),op('COSINE',theta)
            a,b = coords[u],coords[v]
            if mode == 'Bend':
                radius = op('DIVIDE',span,rad)
                r = op('SUBTRACT',radius,b)
                zero = op('LESS_THAN',op('ABSOLUTE',rad),.00001)
                coords[u] = op('ADD',mid,op('ADD',op('MULTIPLY',r,sin),op('MULTIPLY',delta,zero)))
                coords[v] = op('SUBTRACT',radius,op('MULTIPLY',r,cos))
            else:
                coords[u] = op('SUBTRACT',op('MULTIPLY',a,cos),op('MULTIPLY',b,sin))
                coords[v] = op('ADD',op('MULTIPLY',a,sin),op('MULTIPLY',b,cos))
        for src,dst in zip(coords,xyz_out.inputs):
            link(src,dst)
        link(xyz_out.outputs[0],result.inputs['Position'])
        return dict(node=result,inputs=dict(Mesh=[result.inputs[0],bounds.inputs[0]],Angle=factor.inputs[0]),
                    outputs=dict(Mesh=result.outputs[0]))

    def _n_curve_to_mesh(self, node_id, data):
        node = self._new("GeometryNodeCurveToMesh")
        inputs = {
            "Curve": _iyg_find_socket(node.inputs, "Curve"),
            "Radius": _iyg_find_socket(node.inputs, "Scale"),
            "FillCaps": _iyg_find_socket(node.inputs, "Fill Caps"),
        }
        profile_socket = _iyg_find_socket(node.inputs, "Profile Curve")
        if (node_id, "ProfileCurve") in self.incoming:
            inputs["ProfileCurve"] = profile_socket
        else:
            profile = self._new("GeometryNodeCurvePrimitiveCircle")
            profile.inputs["Radius"].default_value = 1.0
            if profile_socket is not None:
                self.ng.links.new(profile.outputs[0], profile_socket)
            inputs["Resolution"] = _iyg_find_socket(profile.inputs, "Resolution")
        info = {"node": node, "inputs": inputs,
                "outputs": {"Mesh": _iyg_find_socket(node.outputs, "Mesh")}}
        self._apply_defaults(313, data, info)
        return info

    def _n_camera_follow_curve(self, node_id, data):
        passthrough = self._new("GeometryNodeSetPosition")
        sample = self._new("GeometryNodeSampleCurve")
        _iyg_set_prop(sample, "mode", "FACTOR")
        curves = _iyg_find_socket(sample.inputs, "Curves")
        if curves is not None:
            self.ng.links.new(passthrough.outputs[0], curves)
        info = {"node": passthrough, "inputs": {
            "Geometry": _iyg_find_socket(passthrough.inputs, "Geometry"),
            "Progress": _iyg_find_socket(sample.inputs, "Factor"),
        }, "outputs": {
            "Geometry": _iyg_find_socket(passthrough.outputs, "Geometry"),
            "Position": _iyg_find_socket(sample.outputs, "Position"),
            "Direction": _iyg_find_socket(sample.outputs, "Tangent"),
        }}
        self._apply_defaults(324, data, info)
        return info

    # ── Points / instances ──
    def _n_distribute_points(self, node_id, data):
        node = self._new("GeometryNodeDistributePointsOnFaces")
        area = self._new("GeometryNodeInputMeshFaceArea")
        statistic = self._new("GeometryNodeAttributeStatistic")
        _iyg_set_prop(statistic, "data_type", "FLOAT")
        _iyg_set_prop(statistic, "domain", "FACE")
        divide = self._new("ShaderNodeMath")
        _iyg_set_prop(divide, "operation", "DIVIDE")
        area_socket = _iyg_find_socket(area.outputs, "Area")
        attribute_socket = _iyg_find_socket(statistic.inputs, "Attribute")
        if area_socket is not None and attribute_socket is not None:
            self.ng.links.new(area_socket, attribute_socket)
        total_socket = _iyg_find_socket(statistic.outputs, "Sum")
        if total_socket is not None:
            self.ng.links.new(total_socket, divide.inputs[1])
        density_socket = _iyg_find_socket(node.inputs, "Density")
        if density_socket is not None:
            self.ng.links.new(divide.outputs[0], density_socket)
        info = {"node": node, "inputs": {
            "Mesh": [_iyg_find_socket(node.inputs, "Mesh"),
                     _iyg_find_socket(statistic.inputs, "Geometry")],
            "Count": divide.inputs[0],
            "Seed": _iyg_find_socket(node.inputs, "Seed"),
        }, "outputs": {
            "Points": _iyg_find_socket(node.outputs, "Points"),
            "Normal": _iyg_find_socket(node.outputs, "Normal"),
            "Rotation": _iyg_find_socket(node.outputs, "Rotation"),
        }}
        self._apply_defaults(400, data, info)
        return info

    def _to_rotation(self, socket):
        if socket is None:
            return None
        if getattr(socket, "type", None) == "ROTATION":
            return socket
        convert = self._new("FunctionNodeEulerToRotation")
        self.ng.links.new(socket, convert.inputs[0])
        return convert.outputs[0]

    def _wire_instance_normal(self, node_id, align_node):
        source_socket = None
        link = self.incoming.get((node_id, "Points"))
        if link is not None:
            source_map = self.maps.get(link[0])
            if source_map is not None:
                candidate = source_map.get("outputs", {}).get("Normal")
                if candidate is not None and getattr(candidate, "type", None) == "VECTOR":
                    source_socket = candidate
        if source_socket is None:
            normal = self._new("GeometryNodeInputNormal")
            source_socket = _iyg_find_socket(normal.outputs, "Normal")
        vector_socket = _iyg_find_socket(align_node.inputs, "Vector")
        if source_socket is not None and vector_socket is not None:
            self.ng.links.new(source_socket, vector_socket)

    def _n_instance_on_points(self, node_id, data):
        node = self._new("GeometryNodeInstanceOnPoints")
        rotation_input = _iyg_find_socket(node.inputs, "Rotation")
        inputs = {
            "Points": _iyg_find_socket(node.inputs, "Points"),
            "Selection": _iyg_find_socket(node.inputs, "Selection"),
            "Instance": _iyg_find_socket(node.inputs, "Instance"),
            "Scale": _iyg_find_socket(node.inputs, "Scale"),
        }
        if (node_id, "Rotation") in self.incoming:
            multiply = self._new("ShaderNodeVectorMath")
            _iyg_set_prop(multiply, "operation", "MULTIPLY")
            multiply.inputs[1].default_value = (_IYG_DEG, _IYG_DEG, _IYG_DEG)
            euler_to_rotation = self._new("FunctionNodeEulerToRotation")
            self.ng.links.new(multiply.outputs[0], euler_to_rotation.inputs[0])
            add_rotation = euler_to_rotation.outputs[0]
            inputs["Rotation"] = multiply.inputs[0]
        else:
            value = _iyg_vec3(_iyg_param(data, "Rotation", (0.0, 0.0, 0.0)))
            euler_to_rotation = self._new("FunctionNodeEulerToRotation")
            euler_to_rotation.inputs[0].default_value = tuple(x * _IYG_DEG for x in value)
            add_rotation = euler_to_rotation.outputs[0]
            inputs["Rotation"] = None
        align = _iyg_bool(_iyg_param(data, "AlignRotation", True), True)
        if align:
            align_node = self._new("FunctionNodeAlignEulerToVector")
            _iyg_set_prop(align_node, "axis", "Y")
            self.deferred.append(lambda nid=node_id, an=align_node: self._wire_instance_normal(nid, an))
            align_rotation = self._to_rotation(align_node.outputs[0])
            combine = self._new("FunctionNodeRotateRotation")
            if align_rotation is not None:
                self.ng.links.new(align_rotation, combine.inputs[0])
            self.ng.links.new(add_rotation, combine.inputs[1])
            if rotation_input is not None:
                self.ng.links.new(combine.outputs[0], rotation_input)
        elif rotation_input is not None:
            self.ng.links.new(add_rotation, rotation_input)
        info = {"node": node, "inputs": inputs,
                "outputs": {"Instances": _iyg_find_socket(node.outputs, "Instances")}}
        self._apply_defaults(402, data, info)
        return info

    # ── Textures ──
    def _wire_position_default(self, node_id, node):
        vector_socket = _iyg_find_socket(node.inputs, "Vector")
        if (node_id, "Vector") in self.incoming:
            return vector_socket
        position = self._new("GeometryNodeInputPosition")
        position_socket = _iyg_find_socket(position.outputs, "Position")
        if position_socket is not None and vector_socket is not None:
            self.ng.links.new(position_socket, vector_socket)
        return None

    def _n_noise_texture(self, node_id, data):
        node = self._new("ShaderNodeTexNoise")
        w_linked = (node_id, "W") in self.incoming
        w_value = _iyg_num(_iyg_param(data, "W", 0.0), 0.0)
        _iyg_set_prop(node, "noise_dimensions", "4D" if (w_linked or abs(w_value) > 1e-9) else "3D")
        inputs = {
            "Vector": self._wire_position_default(node_id, node),
            "W": _iyg_find_socket(node.inputs, "W"),
            "Scale": _iyg_find_socket(node.inputs, "Scale"),
            "Detail": _iyg_find_socket(node.inputs, "Detail"),
        }
        info = {"node": node, "inputs": inputs, "outputs": {
            "Fac": _iyg_find_socket(node.outputs, "Fac"),
            "Vector": _iyg_find_socket(node.outputs, "Color"),
        }}
        self._apply_defaults(500, data, info)
        return info

    def _n_wave_texture(self, node_id, data):
        node = self._new("ShaderNodeTexWave")
        direction = str(_iyg_param(data, "Direction", "X")).strip().lower()
        if direction == "spherical":
            _iyg_set_prop(node, "wave_type", "RINGS")
            _iyg_set_prop(node, "rings_direction", "SPHERICAL")
        else:
            _iyg_set_prop(node, "wave_type", "BANDS")
            _iyg_set_prop(node, "bands_direction",
                          {"x": "X", "y": "Y", "z": "Z"}.get(direction, "X"))
        profile = _iyg_param(data, "Profile", "Sin")
        _iyg_set_prop(node, "wave_profile",
                      _iyg_map_enum(profile, {"sin": "SIN", "saw": "SAW", "tri": "TRI"}))
        detail = _iyg_find_socket(node.inputs, "Detail")
        if detail is not None:
            detail.default_value = 0.0
        inputs = {
            "Vector": self._wire_position_default(node_id, node),
            "Scale": _iyg_find_socket(node.inputs, "Scale"),
            "Distortion": _iyg_find_socket(node.inputs, "Distortion"),
            "PhaseOffset": _iyg_find_socket(node.inputs, "Phase Offset"),
        }
        info = {"node": node, "inputs": inputs,
                "outputs": {"Fac": _iyg_find_socket(node.outputs, "Fac")}}
        self._apply_defaults(501, data, info)
        return info

    def _n_voronoi_texture(self, node_id, data):
        node = self._new("ShaderNodeTexVoronoi")
        _iyg_set_prop(node, "voronoi_dimensions", "3D")
        _iyg_set_prop(node, "distance", "EUCLIDEAN")
        _iyg_set_prop(node, "feature", "F1")
        inputs = {
            "Vector": self._wire_position_default(node_id, node),
            "Scale": _iyg_find_socket(node.inputs, "Scale"),
            "Randomness": _iyg_find_socket(node.inputs, "Randomness"),
        }
        info = {"node": node, "inputs": inputs,
                "outputs": {"Distance": _iyg_find_socket(node.outputs, "Distance")}}
        self._apply_defaults(502, data, info)
        return info

    # ── Planar primitives / operators ──
    def _n_planar_primitive(self, node_id, data):
        shape = _iyg_norm(_iyg_param(data, "Shape", "Ellipse"))
        star = shape == "star"
        node = self._new("GeometryNodeCurveStar" if star else "GeometryNodeCurvePrimitiveCircle")
        _iyg_set_prop(node, "mode", "RADIUS" if shape in ("ellipse", "circle") else "POINTS")
        resolution = _iyg_find_socket(node.inputs, "Point Count")
        if resolution is None:
            resolution = _iyg_find_socket(node.inputs, "Resolution")
        if resolution is not None:
            resolution.default_value = (max(3, _iyg_int(_iyg_param(data, "Sides", 5), 5))
                                        if shape not in ("ellipse", "circle") else 32)
        radius = _iyg_find_socket(node.inputs, "Radius")
        if radius is not None:
            radius.default_value = 0.5
        if star:
            _iyg_set_default(_iyg_find_socket(node.inputs, "Points"),
                             max(3, _iyg_int(_iyg_param(data, "Sides", 5), 5)))
            _iyg_set_default(_iyg_find_socket(node.inputs, "Outer Radius"), 0.5)
            _iyg_set_default(_iyg_find_socket(node.inputs, "Inner Radius"),
                             0.5 * _iyg_num(_iyg_param(data, "Inner", 0.5), 0.5))
        transform = self._new("GeometryNodeTransform")
        transform.inputs["Scale"].default_value = (
            _iyg_dim(data, "Width", 1.0),
            _iyg_dim(data, "Height", 1.0), 1.0)
        self.ng.links.new(node.outputs[0], transform.inputs["Geometry"])
        fill = self._new("GeometryNodeFillCurve")
        _iyg_set_prop(fill, "mode", "NGONS")
        self.ng.links.new(_iyg_find_socket(transform.outputs, "Geometry"),
                          _iyg_find_socket(fill.inputs, "Curve"))
        return {"node": fill, "inputs": {}, "outputs": {"Geometry": _iyg_find_socket(fill.outputs, "Mesh")}}

    def _n_rectangle(self, node_id, data):
        node = self._new("GeometryNodeCurvePrimitiveQuadrilateral")
        _iyg_set_prop(node, "mode", "RECTANGLE")
        _iyg_set_default(_iyg_find_socket(node.inputs, "Width"), _iyg_dim(data, "Width", 1.0))
        _iyg_set_default(_iyg_find_socket(node.inputs, "Height"), _iyg_dim(data, "Height", 1.0))
        curve = _iyg_find_socket(node.outputs, "Curve")
        corner = _iyg_dim(data, "Corner")
        if corner > 0.0:
            fillet = self._new("GeometryNodeFilletCurve")
            _iyg_set_prop(fillet, "mode", "POLY")
            self.ng.links.new(curve, _iyg_find_socket(fillet.inputs, "Curve"))
            _iyg_set_default(_iyg_find_socket(fillet.inputs, "Radius"), corner)
            curve = _iyg_find_socket(fillet.outputs, "Curve")
        fill = self._new("GeometryNodeFillCurve")
        _iyg_set_prop(fill, "mode", "NGONS")
        self.ng.links.new(curve, _iyg_find_socket(fill.inputs, "Curve"))
        return {"node": fill, "inputs": {}, "outputs": {"Geometry": _iyg_find_socket(fill.outputs, "Mesh")}}

    def _n_transform_2d(self, node_id, data):
        node = self._new("GeometryNodeTransform")
        translation = self._new("ShaderNodeCombineXYZ")
        translation.inputs["X"].default_value = _iyg_dim(data, "X")
        translation.inputs["Y"].default_value = _iyg_dim(data, "Y")
        self.ng.links.new(translation.outputs[0], _iyg_find_socket(node.inputs, "Translation"))
        angle = self._new("ShaderNodeMath")
        angle.operation = "MULTIPLY"
        angle.inputs[1].default_value = _IYG_DEG
        angle.inputs[0].default_value = _iyg_num(_iyg_param(data, "Angle", 0.0))
        euler = self._new("ShaderNodeCombineXYZ")
        self.ng.links.new(angle.outputs[0], euler.inputs["Z"])
        rotation = self._new("FunctionNodeEulerToRotation")
        self.ng.links.new(euler.outputs[0], rotation.inputs[0])
        self.ng.links.new(rotation.outputs[0], _iyg_find_socket(node.inputs, "Rotation"))
        scale = self._new("ShaderNodeCombineXYZ")
        factor = _iyg_num(_iyg_param(data, "Scale", 1.0), 1.0)
        scale.inputs["X"].default_value = scale.inputs["Y"].default_value = factor
        scale.inputs["Z"].default_value = 1.0
        self.ng.links.new(scale.outputs[0], _iyg_find_socket(node.inputs, "Scale"))
        return {"node": node, "inputs": {
            "Geometry": _iyg_find_socket(node.inputs, "Geometry"),
            "X": translation.inputs["X"], "Y": translation.inputs["Y"],
            "Angle": angle.inputs[0], "Scale": [scale.inputs["X"], scale.inputs["Y"]]},
            "outputs": {"Geometry": _iyg_find_socket(node.outputs, "Geometry")}}

    def _n_time_wave(self, node_id, data):
        time = self._n_scene_time(node_id, {})
        phase = self._new("ShaderNodeMath")
        phase.operation = "SUBTRACT"
        self.ng.links.new(time["outputs"]["Seconds"], phase.inputs[0])
        phase.inputs[1].default_value = _iyg_num(_iyg_param(data, "Delay", 0.0))
        period = self._new("ShaderNodeMath")
        period.operation = "DIVIDE"
        period.inputs[0].default_value = 2.0 * math.pi
        period.inputs[1].default_value = max(abs(_iyg_num(_iyg_param(data, "Period", 1.0), 1.0)), 1e-12)
        speed = self._new("ShaderNodeMath")
        speed.operation = "MULTIPLY"
        self.ng.links.new(phase.outputs[0], speed.inputs[0])
        self.ng.links.new(period.outputs[0], speed.inputs[1])
        sine = self._new("ShaderNodeMath")
        sine.operation = "SINE"
        self.ng.links.new(speed.outputs[0], sine.inputs[0])
        sine.inputs[1].default_value = 0.0
        amp = self._new("ShaderNodeMath")
        amp.operation = "MULTIPLY"
        self.ng.links.new(sine.outputs[0], amp.inputs[0])
        amp.inputs[1].default_value = _iyg_num(_iyg_param(data, "Amplitude", 1.0), 1.0)
        offset = self._new("ShaderNodeMath")
        offset.operation = "ADD"
        self.ng.links.new(amp.outputs[0], offset.inputs[0])
        offset.inputs[1].default_value = _iyg_num(_iyg_param(data, "Offset", 0.0))
        return {"node": offset, "inputs": {
            "Period": period.inputs[1], "Delay": phase.inputs[1],
            "Amplitude": amp.inputs[1], "Offset": offset.inputs[1]},
            "outputs": {"Value": offset.outputs[0]}}

    def _n_radial_replicator(self, node_id, data):
        circle = self._new("GeometryNodeCurvePrimitiveCircle")
        _iyg_set_prop(circle, "mode", "RADIUS")
        radius = self._new("ShaderNodeMath")
        radius.operation = "MULTIPLY"
        radius.inputs[0].default_value = _iyg_num(_iyg_param(data, "Radius", 1.0), 1.0)
        unit_scale = _iyg_num(_iyg_param(data, "UnitScale", 100.0), 100.0)
        radius.inputs[1].default_value = 1.0 / max(abs(unit_scale), 1e-12)
        self.ng.links.new(radius.outputs[0], circle.inputs["Radius"])
        count = max(1, _iyg_int(_iyg_param(data, "Count", 8), 8))
        circle.inputs["Resolution"].default_value = count
        rotate = self._new("GeometryNodeTransform")
        angle = self._new("ShaderNodeMath")
        angle.operation = "MULTIPLY"
        angle.inputs[0].default_value = _iyg_num(_iyg_param(data, "Angle", 0.0))
        angle.inputs[1].default_value = _IYG_DEG
        angle_xyz = self._new("ShaderNodeCombineXYZ")
        self.ng.links.new(angle.outputs[0], angle_xyz.inputs["Z"])
        angle_rotation = self._new("FunctionNodeEulerToRotation")
        self.ng.links.new(angle_xyz.outputs[0], angle_rotation.inputs[0])
        self.ng.links.new(angle_rotation.outputs[0], _iyg_find_socket(rotate.inputs, "Rotation"))
        self.ng.links.new(circle.outputs[0], _iyg_find_socket(rotate.inputs, "Geometry"))
        points = self._new("GeometryNodeCurveToPoints")
        _iyg_set_prop(points, "mode", "COUNT")
        points.inputs["Count"].default_value = count
        self.ng.links.new(_iyg_find_socket(rotate.outputs, "Geometry"), points.inputs["Curve"])
        instance = self._new("GeometryNodeInstanceOnPoints")
        self.ng.links.new(points.outputs["Points"], instance.inputs["Points"])
        spin = self._new("ShaderNodeMath")
        spin.operation = "MULTIPLY"
        spin.inputs[0].default_value = _iyg_num(_iyg_param(data, "Spin", 0.0))
        spin.inputs[1].default_value = _IYG_DEG
        spin_xyz = self._new("ShaderNodeCombineXYZ")
        self.ng.links.new(spin.outputs[0], spin_xyz.inputs["Z"])
        spin_rotation = self._new("FunctionNodeEulerToRotation")
        self.ng.links.new(spin_xyz.outputs[0], spin_rotation.inputs[0])
        self.ng.links.new(spin_rotation.outputs[0], instance.inputs["Rotation"])
        scale = self._new("ShaderNodeCombineXYZ")
        scale_value = _iyg_num(_iyg_param(data, "Scale", 1.0), 1.0)
        scale.inputs["X"].default_value = scale.inputs["Y"].default_value = scale_value
        scale.inputs["Z"].default_value = 1.0
        self.ng.links.new(scale.outputs[0], instance.inputs["Scale"])
        return {"node": instance, "inputs": {
            "Geometry": _iyg_find_socket(instance.inputs, "Instance"),
            "Count": [_iyg_find_socket(circle.inputs, "Resolution"), _iyg_find_socket(points.inputs, "Count")],
            "Radius": radius.inputs[0],
            "Angle": angle.inputs[0], "Spin": spin.inputs[0],
            "Scale": [scale.inputs["X"], scale.inputs["Y"]]},
            "outputs": {"Geometry": _iyg_find_socket(instance.outputs, "Instances")}}

    def _n_grid_replicator(self, node_id, data):
        grid = self._new("GeometryNodeMeshGrid")
        cols = max(1, _iyg_int(_iyg_param(data, "Columns", 3), 3))
        rows = max(1, _iyg_int(_iyg_param(data, "Rows", 3), 3))
        step_x = self._new("ShaderNodeMath")
        step_x.operation = "MULTIPLY"
        step_x.inputs[0].default_value = _iyg_num(_iyg_param(data, "StepX", 1.0), 1.0)
        unit_scale = max(abs(_iyg_num(_iyg_param(data, "UnitScale", 100.0), 100.0)), 1e-12)
        step_x.inputs[1].default_value = max(cols-1, 0) / unit_scale
        step_y = self._new("ShaderNodeMath")
        step_y.operation = "MULTIPLY"
        step_y.inputs[0].default_value = _iyg_num(_iyg_param(data, "StepY", 1.0), 1.0)
        step_y.inputs[1].default_value = max(rows-1, 0) / unit_scale
        self.ng.links.new(step_x.outputs[0], grid.inputs["Size X"])
        self.ng.links.new(step_y.outputs[0], grid.inputs["Size Y"])
        grid.inputs["Vertices X"].default_value = cols
        grid.inputs["Vertices Y"].default_value = rows
        instance = self._new("GeometryNodeInstanceOnPoints")
        self.ng.links.new(grid.outputs["Mesh"], instance.inputs["Points"])
        scale_value = _iyg_num(_iyg_param(data, "Scale", 1.0), 1.0)
        scale = self._new("ShaderNodeCombineXYZ")
        scale.inputs["X"].default_value = scale.inputs["Y"].default_value = scale_value
        scale.inputs["Z"].default_value = 1.0
        self.ng.links.new(scale.outputs[0], instance.inputs["Scale"])
        return {"node": instance, "inputs": {
            "Geometry": _iyg_find_socket(instance.inputs, "Instance"),
            "Columns": _iyg_find_socket(grid.inputs, "Vertices X"),
            "Rows": _iyg_find_socket(grid.inputs, "Vertices Y"),
            "StepX": step_x.inputs[0], "StepY": step_y.inputs[0],
            "Scale": [scale.inputs["X"], scale.inputs["Y"]]},
            "outputs": {"Geometry": _iyg_find_socket(instance.outputs, "Instances")}}

    def _n_path(self, node_id, data):
        # Paths are static control points; use a Blender curve datablock, then
        # expose it through Object Info so the graph remains evaluable.
        try:
            points = json.loads(_iyg_param(data, "Points", "[[-0.5,0],[0,0.5],[0.5,0]]"))
        except (TypeError, ValueError):
            points = []
        points = [(_iyg_num(p[0]), _iyg_num(p[1])) for p in points
                  if isinstance(p, (list, tuple)) and len(p) >= 2]
        if not points:
            empty = self._new("GeometryNodeCurvePrimitiveLine")
            for socket in empty.inputs:
                if getattr(socket, "type", None) == "VECTOR":
                    socket.default_value = (0.0, 0.0, 0.0)
            return {"node": empty, "inputs": {},
                    "outputs": {"Geometry": _iyg_find_socket(empty.outputs, "Curve")}}
        curve = self.bpy.data.curves.new("SVVM 2D Path", "CURVE")
        curve.dimensions = "3D"
        curve.resolution_u = 1
        curve.bevel_depth = max(0.0, _iyg_dim(data, "Thickness", 0.05))
        spline = curve.splines.new("POLY")
        spline.points.add(max(0, len(points)-1))
        scale = _iyg_num(_iyg_param(data, "UnitScale", 100.0), 100.0)
        for point, (x, y) in zip(spline.points, points):
            point.co = (x / scale, y / scale, 0.0, 1.0)
        spline.use_cyclic_u = _iyg_bool(_iyg_param(data, "Closed", False))
        obj = self.bpy.data.objects.new("SVVM 2D Path", curve)
        self.bpy.context.scene.collection.objects.link(obj)
        info = self._new("GeometryNodeObjectInfo")
        _iyg_set_prop(info, "transform_space", "ORIGINAL")
        object_input = _iyg_find_socket(info.inputs, "Object")
        if object_input is not None:
            object_input.default_value = obj
        return {"node": info, "inputs": {}, "outputs": {"Geometry": _iyg_find_socket(info.outputs, "Geometry")}}

    # ── Math / fields ──
    def _n_easing(self, node_id, data):
        def math_value(operation, a, b=None):
            node = self._new("ShaderNodeMath")
            node.operation = operation
            for index, value in enumerate((a, b) if b is not None else (a,)):
                if hasattr(value, "is_output"):
                    self.ng.links.new(value, node.inputs[index])
                else:
                    node.inputs[index].default_value = value
            return node.outputs[0]

        progress_node = self._new("ShaderNodeMath")
        progress_node.operation = "ADD"
        if (node_id, "Progress") not in self.incoming:
            progress = _iyg_param(data, "Progress")
            if progress is None:
                scene_time = self._n_scene_time(node_id, {})
                self.ng.links.new(scene_time["outputs"]["Progress"], progress_node.inputs[0])
            else:
                progress_node.inputs[0].default_value = _iyg_num(progress)
        progress_node.inputs[1].default_value = 0.0
        progress = math_value("MINIMUM", math_value("MAXIMUM", progress_node.outputs[0], 0.0), 1.0)
        x1 = _iyg_num(_iyg_param(data, "X1", 0.42), 0.42)
        y1 = _iyg_num(_iyg_param(data, "Y1", 0.0))
        x2 = _iyg_num(_iyg_param(data, "X2", 0.58), 0.58)
        y2 = _iyg_num(_iyg_param(data, "Y2", 1.0), 1.0)
        t = progress
        for _ in range(6):
            one_minus_t = math_value("SUBTRACT", 1.0, t)
            t2 = math_value("MULTIPLY", t, t)
            u2 = math_value("MULTIPLY", one_minus_t, one_minus_t)
            first = math_value("MULTIPLY", math_value("MULTIPLY",
                math_value("MULTIPLY", 3.0, u2), t), x1)
            second = math_value("MULTIPLY", math_value("MULTIPLY",
                math_value("MULTIPLY", 3.0, one_minus_t), t2), x2)
            third = math_value("MULTIPLY", t2, t)
            x = math_value("ADD", math_value("ADD", first, second), third)
            dx_first = math_value("MULTIPLY", math_value("MULTIPLY", 2.0,
                math_value("MULTIPLY", one_minus_t, t)), (x2 - x1))
            dx = math_value("MULTIPLY", 3.0,
                math_value("ADD", math_value("ADD",
                    math_value("MULTIPLY", u2, x1), dx_first),
                    math_value("MULTIPLY", t2, 1.0 - x2)))
            delta = math_value("DIVIDE", math_value("SUBTRACT", x, progress), dx)
            t = math_value("MINIMUM", math_value("MAXIMUM", math_value("SUBTRACT", t, delta), 0.0), 1.0)
        u = math_value("SUBTRACT", 1.0, t)
        y = math_value("ADD",
            math_value("ADD", math_value("MULTIPLY", 3.0 * y1,
                math_value("MULTIPLY", math_value("MULTIPLY", u, u), t)),
                math_value("MULTIPLY", 3.0 * y2, math_value("MULTIPLY", u, math_value("MULTIPLY", t, t)))),
            math_value("MULTIPLY", math_value("MULTIPLY", t, t), t))
        start = _iyg_num(_iyg_param(data, "From", 0.0))
        end = _iyg_num(_iyg_param(data, "To", 1.0), 1.0)
        value = math_value("ADD", start, math_value("MULTIPLY", y, end - start))
        return {"node": value.node, "inputs": {"Progress": progress_node.inputs[0]},
                "outputs": {"Value": value}}

    def _n_math(self, node_id, data):
        node = self._new("ShaderNodeMath")
        op = _iyg_param(data, "Op", "Add")
        _iyg_set_prop(node, "operation", _iyg_map_enum(op, _MATH_OPS))
        info = {"node": node, "inputs": {"A": node.inputs[0], "B": node.inputs[1]},
                "outputs": {"Value": node.outputs[0]}}
        self._apply_defaults(600, data, info)
        return info

    def _n_vector_math(self, node_id, data):
        node = self._new("ShaderNodeVectorMath")
        op = _iyg_param(data, "Op", "Add")
        _iyg_set_prop(node, "operation", _iyg_map_enum(op, _VECMATH_OPS))
        info = {"node": node, "inputs": {
            "A": node.inputs[0], "B": node.inputs[1], "Scale": node.inputs[3],
        }, "outputs": {
            "Vector": node.outputs[0], "Value": node.outputs[1],
        }}
        self._apply_defaults(602, data, info)
        return info

    def _n_color_ramp(self, node_id, data):
        node = self._new("ShaderNodeValToRGB")
        interpolation = _iyg_param(data, "Interpolation", "Linear")
        mapped = _iyg_map_enum(interpolation, {"linear": "LINEAR", "ease": "EASE", "constant": "CONSTANT"})
        try:
            node.color_ramp.interpolation = mapped
        except (TypeError, ValueError, AttributeError):
            pass
        stops = _iyg_parse_ramp(_iyg_param(data, "RampStops", "0:0:0:0;1:1:1:1"))
        _iyg_apply_ramp(node.color_ramp, stops)
        color = _iyg_find_socket(node.outputs, "Color")
        separate = self._new("FunctionNodeSeparateColor")
        if color is not None:
            self.ng.links.new(color, separate.inputs[0])
        def weighted(channel, weight):
            multiply = self._new("ShaderNodeMath")
            _iyg_set_prop(multiply, "operation", "MULTIPLY")
            multiply.inputs[1].default_value = weight
            channel_socket = _iyg_find_socket(separate.outputs, channel)
            if channel_socket is not None:
                self.ng.links.new(channel_socket, multiply.inputs[0])
            return multiply.outputs[0]
        red = weighted("Red", 0.2126)
        green = weighted("Green", 0.7152)
        blue = weighted("Blue", 0.0722)
        add_rg = self._new("ShaderNodeMath")
        _iyg_set_prop(add_rg, "operation", "ADD")
        self.ng.links.new(red, add_rg.inputs[0])
        self.ng.links.new(green, add_rg.inputs[1])
        add_rgb = self._new("ShaderNodeMath")
        _iyg_set_prop(add_rgb, "operation", "ADD")
        self.ng.links.new(add_rg.outputs[0], add_rgb.inputs[0])
        self.ng.links.new(blue, add_rgb.inputs[1])
        info = {"node": node, "inputs": {"Fac": _iyg_find_socket(node.inputs, "Fac")},
                "outputs": {"Color": color, "Value": add_rgb.outputs[0]}}
        self._apply_defaults(606, data, info)
        return info

    def _n_mix(self, node_id, data):
        float_node = self._new("ShaderNodeMix")
        _iyg_set_prop(float_node, "data_type", "FLOAT")
        vector_node = self._new("ShaderNodeMix")
        _iyg_set_prop(vector_node, "data_type", "VECTOR")
        clamp = _iyg_bool(_iyg_param(data, "Clamp", True), True)
        _iyg_set_prop(float_node, "clamp_factor", clamp)
        _iyg_set_prop(vector_node, "clamp_factor", clamp)
        inputs = {
            "Factor": [_iyg_find_socket(float_node.inputs, "Factor_Float"),
                       _iyg_find_socket(vector_node.inputs, "Factor_Float")],
            "A": _iyg_find_socket(float_node.inputs, "A_Float"),
            "B": _iyg_find_socket(float_node.inputs, "B_Float"),
            "VecA": _iyg_find_socket(vector_node.inputs, "A_Vector"),
            "VecB": _iyg_find_socket(vector_node.inputs, "B_Vector"),
        }
        outputs = {
            "Result": _iyg_find_socket(float_node.outputs, "Result_Float"),
            "VecResult": _iyg_find_socket(vector_node.outputs, "Result_Vector"),
        }
        info = {"node": float_node, "inputs": inputs, "outputs": outputs}
        self._apply_defaults(607, data, info)
        return info

    def _n_switch(self, node_id, data):
        geometry = self._new("GeometryNodeSwitch")
        _iyg_set_prop(geometry, "input_type", "GEOMETRY")
        float_node = self._new("GeometryNodeSwitch")
        _iyg_set_prop(float_node, "input_type", "FLOAT")
        vector = self._new("GeometryNodeSwitch")
        _iyg_set_prop(vector, "input_type", "VECTOR")
        def switch_socket(node):
            return _iyg_find_socket(node.inputs, "Switch")
        def false_socket(node):
            return _iyg_find_socket(node.inputs, "False")
        def true_socket(node):
            return _iyg_find_socket(node.inputs, "True")
        inputs = {
            "Switch": [switch_socket(geometry), switch_socket(float_node), switch_socket(vector)],
            "FalseGeo": false_socket(geometry), "TrueGeo": true_socket(geometry),
            "FalseFloat": false_socket(float_node), "TrueFloat": true_socket(float_node),
            "FalseVec": false_socket(vector), "TrueVec": true_socket(vector),
        }
        outputs = {
            "OutputGeo": _iyg_find_socket(geometry.outputs, "Output"),
            "OutputFloat": _iyg_find_socket(float_node.outputs, "Output"),
            "OutputVec": _iyg_find_socket(vector.outputs, "Output"),
        }
        info = {"node": geometry, "inputs": inputs, "outputs": outputs}
        self._apply_defaults(610, data, info)
        return info


def _iyg_find_socket_from_map(outputs, name):
    if not isinstance(outputs, dict):
        return None
    if name in outputs:
        return outputs[name]
    target = _iyg_norm(name)
    for candidate, socket in outputs.items():
        if _iyg_norm(candidate) == target:
            return socket
    return None


def _iyg_find_input_from_map(inputs, name):
    if not isinstance(inputs, dict):
        return None
    if name in inputs:
        return inputs[name]
    target = _iyg_norm(name)
    for candidate, sockets in inputs.items():
        if _iyg_norm(candidate) == target:
            return sockets
    return None


def iy_geometry(obj, raw):
    """Create a Geometry Nodes modifier on ``obj`` from Iyahon GeometryNodesJson.

    Returns the new modifier, or None for empty/invalid-empty input.
    """
    if obj is None or not hasattr(obj, "modifiers"):
        raise ValueError("iy_geometry requires a Blender object")
    parsed = _iyg_parse(raw)
    if parsed is None:
        return None
    nodes, links = parsed
    import bpy

    node_group = bpy.data.node_groups.new("GeometryNodes", "GeometryNodeTree")
    try:
        node_group.interface.new_socket("Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
        node_group.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
        builder = _IYG_Builder(bpy, node_group, nodes, links)
        builder.build()
    except Exception:
        bpy.data.node_groups.remove(node_group)
        raise
    modifier = obj.modifiers.new(name="GeometryNodes", type="NODES")
    if modifier is None:
        bpy.data.node_groups.remove(node_group)
        raise ValueError(f"Geometry Nodes modifier not supported on {obj.name!r}")
    modifier.node_group = node_group
    return modifier
