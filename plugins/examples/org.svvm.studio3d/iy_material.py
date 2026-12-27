"""Iyahon MaterialNodeGraph -> Blender material node tree adapter.

``graph`` is the JSON dict from upstream
``Viewport3D/Shading/MaterialNodeGraph.cs`` (PascalCase, numeric or string
node types).  Only allowlisted node types are mapped; untrusted node/link
counts are bounded.  No ``bpy`` import happens at module import time and no
script drivers or dynamic execution are created.
"""

import math
from pathlib import Path

_IYM_MAX_NODES = 512
_IYM_MAX_LINKS = 2048
_IYM_MAX_PARAMS = 128
_IYM_MAX_RAMP_STOPS = 64
_IYM_MAX_PATH = 4096

# type id -> Blender node id, C# socket name -> Blender socket name/identifier.
# Missing input/output names use the C# name (with normalized-name fallback).
_IYM_NODE_TYPES = {
    0: {"bl": "ShaderNodeOutputMaterial", "in": {"Surface": "Surface"}, "out": {}},
    1: {
        "bl": "ShaderNodeBsdfPrincipled",
        "in": {
            "BaseColor": "Base Color",
            "Metallic": "Metallic",
            "Roughness": "Roughness",
            "Ior": "IOR",
            "Alpha": "Alpha",
            "Normal": "Normal",
            "DiffuseRoughness": "Diffuse Roughness",
            "SubsurfaceWeight": "Subsurface Weight",
            "SubsurfaceScale": "Subsurface Scale",
            "SubsurfaceColor": None,
            "Anisotropic": "Anisotropic",
            "AnisotropicRotation": "Anisotropic Rotation",
            "Transmission": "Transmission Weight",
            "CoatWeight": "Coat Weight",
            "CoatRoughness": "Coat Roughness",
            "CoatIor": "Coat IOR",
            "SheenWeight": "Sheen Weight",
            "SheenRoughness": "Sheen Roughness",
            "SheenTint": "Sheen Tint",
            "ThinFilmThickness": "Thin Film Thickness",
            "ThinFilmIor": "Thin Film IOR",
            "EmissionColor": "Emission Color",
            "EmissionStrength": "Emission Strength",
        },
        "out": {"BSDF": "BSDF"},
    },
    2: {"bl": "ShaderNodeEmission", "in": {"Color": "Color", "Strength": "Strength"}, "out": {"Emission": "Emission"}},
    3: {
        "bl": "ShaderNodeMixShader",
        "in": {"Fac": "Fac", "Shader1": "Shader", "Shader2": "Shader_001"},
        "out": {"Shader": "Shader"},
    },
    4: {"bl": "ShaderNodeBsdfDiffuse", "in": {"Color": "Color", "Roughness": "Roughness", "Normal": "Normal"}, "out": {"BSDF": "BSDF"}},
    5: {"bl": "ShaderNodeShaderToRGB", "in": {"Shader": "Shader"}, "out": {"Color": "Color", "Alpha": "Alpha"}},
    10: {"bl": "ShaderNodeTexCoord", "in": {}, "out": {"UV": "UV", "Generated": "Generated", "Object": "Object"}},
    11: {"bl": "ShaderNodeValue", "in": {}, "out": {"Value": "Value"}},
    12: {"bl": "ShaderNodeRGB", "in": {}, "out": {"Color": "Color"}},
    13: {"bl":"ShaderNodeMath","in":{"Speed":1,"Offset":2},"out":{"Time":0,"Frame":0,"Progress":0}},
    14: {
        "bl": "ShaderNodeLayerWeight",
        "in": {"Blend": "Blend", "Normal": "Normal"},
        "out": {"Fresnel": "Fresnel", "Facing": "Facing"},
    },
    15: {"bl": "ShaderNodeFresnel", "in": {"Ior": "IOR", "Normal": "Normal"}, "out": {"Fac": "Fac"}},
    16: {"bl": "ShaderNodeAmbientOcclusion", "in": {"Color": "Color", "Distance": "Distance", "Normal": "Normal"}, "out": {"Color": "Color", "AO": "AO"}},
    17: {"bl": "ShaderNodeWireframe", "in": {"Size": "Size"}, "out": {"Fac": "Fac"}},
    20: {"bl": "ShaderNodeTexImage", "in": {"Vector": "Vector"}, "out": {"Color": "Color", "Alpha": "Alpha"}},
    21: {
        "bl": "ShaderNodeTexNoise",
        "in": {"Vector": "Vector", "Scale": "Scale", "Detail": "Detail", "Roughness": "Roughness", "Lacunarity": "Lacunarity", "Distortion": "Distortion"},
        "out": {"Fac": "Fac", "Color": "Color"},
    },
    22: {
        "bl": "ShaderNodeTexVoronoi",
        "in": {"Vector": "Vector", "Scale": "Scale", "Smoothness": "Smoothness", "Randomness": "Randomness"},
        "out": {"Distance": "Distance", "Color": "Color"},
    },
    23: {
        "bl": "ShaderNodeTexChecker",
        "in": {"Vector": "Vector", "Color1": "Color1", "Color2": "Color2", "Scale": "Scale"},
        "out": {"Color": "Color", "Fac": "Fac"},
    },
    24: {
        "bl": "ShaderNodeTexWave",
        "in": {"Vector": "Vector", "Scale": "Scale", "Distortion": "Distortion", "Detail": "Detail"},
        "out": {"Color": "Color", "Fac": "Fac"},
    },
    25: {"bl": "ShaderNodeTexGradient", "in": {"Vector": "Vector"}, "out": {"Color": "Color", "Fac": "Fac"}},
    26: {
        "bl": "ShaderNodeTexBrick",
        "in": {
            "Vector": "Vector", "Color1": "Color1", "Color2": "Color2", "Mortar": "Mortar",
            "Scale": "Scale", "MortarSize": "Mortar Size", "BrickWidth": "Brick Width", "RowHeight": "Row Height",
        },
        "out": {"Color": "Color", "Fac": "Fac"},
    },
    # Closest Blender equivalent for YMM4 LayerTexture; layer selection has no API.
    27: {"bl": "ShaderNodeTexImage", "in": {"Vector": "Vector"}, "out": {"Color": "Color", "Alpha": "Alpha"}},
    30: {
        "bl": "ShaderNodeMixRGB",
        "in": {"Fac": "Fac", "A": "Color1", "B": "Color2"},
        "out": {"Result": "Color"},
    },
    31: {"bl": "ShaderNodeValToRGB", "in": {"Fac": "Fac"}, "out": {"Color": "Color", "Alpha": "Alpha"}},
    32: {
        "bl": "ShaderNodeHueSaturation",
        "in": {"Hue": "Hue", "Saturation": "Saturation", "Value": "Value", "Fac": "Fac", "Color": "Color"},
        "out": {"Color": "Color"},
    },
    33: {"bl": "ShaderNodeInvert", "in": {"Fac": "Fac", "Color": "Color"}, "out": {"Color": "Color"}},
    34: {"bl": "ShaderNodeBrightContrast", "in": {"Color": "Color", "Bright": "Brightness", "Contrast": "Contrast"}, "out": {"Color": "Color"}},
    40: {
        "bl": "ShaderNodeMapping",
        "in": {"Vector": "Vector", "LocX": None, "LocY": None, "RotZ": None, "ScaleX": None, "ScaleY": None},
        "out": {"Vector": "Vector"},
    },
    41: {"bl": "ShaderNodeBump", "in": {"Strength": "Strength", "Distance": "Distance", "Height": "Height", "Normal": "Normal"}, "out": {"Normal": "Normal"}},
    42: {"bl": "ShaderNodeNormalMap", "in": {"Strength": "Strength", "Color": "Color"}, "out": {"Normal": "Normal"}},
    50: {
        "bl": "ShaderNodeMath",
        "in": {"Value1": "Value", "Value2": "Value_001"},
        "out": {"Value": "Value"},
    },
    51: {
        "bl": "ShaderNodeMapRange",
        "in": {
            "Value": "Value",
            "FromMin": "From Min",
            "FromMax": "From Max",
            "ToMin": "To Min",
            "ToMax": "To Max",
        },
        "out": {"Result": "Result"},
    },
    52: {"bl": "ShaderNodeSeparateColor", "in": {"Color": "Color"}, "out": {"Red": "Red", "Green": "Green", "Blue": "Blue"}},
    53: {"bl": "ShaderNodeCombineColor", "in": {"Red": "Red", "Green": "Green", "Blue": "Blue"}, "out": {"Color": "Color"}},
    54: {"bl": "ShaderNodeRGBToBW", "in": {"Color": "Color"}, "out": {"Val": "Val"}},
    55: {
        "bl": "ShaderNodeVectorMath",
        "in": {"Vector1": "Vector", "Vector2": "Vector_001", "Scale": "Scale"},
        "out": {"Vector": "Vector", "Value": "Value"},
    },
    56: {"bl": "ShaderNodeSeparateXYZ", "in": {"Vector": "Vector"}, "out": {"X": "X", "Y": "Y", "Z": "Z"}},
    57: {"bl": "ShaderNodeCombineXYZ", "in": {"X": "X", "Y": "Y", "Z": "Z"}, "out": {"Vector": "Vector"}},
    58: {
        "bl": "ShaderNodeMix",
        "in": {
            "Fac": "Factor_Float",
            "A": "A_Float",
            "B": "B_Float",
            "VecA": "A_Vector",
            "VecB": "B_Vector",
        },
        "out": {"Result": "Result_Float", "Vector": "Result_Vector"},
    },
}

_IYM_TYPE_NAMES = {
    "MaterialOutput": 0,
    "PrincipledBsdf": 1,
    "Emission": 2,
    "MixShader": 3,
    "DiffuseBsdf": 4,
    "ShaderToRgb": 5,
    "TexCoord": 10,
    "Value": 11,
    "RgbColor": 12,
    "TimeInfo": 13,
    "LayerWeight": 14,
    "Fresnel": 15,
    "AmbientOcclusion": 16,
    "Wireframe": 17,
    "ImageTexture": 20,
    "NoiseTexture": 21,
    "VoronoiTexture": 22,
    "CheckerTexture": 23,
    "WaveTexture": 24,
    "GradientTexture": 25,
    "BrickTexture": 26,
    "LayerTexture": 27,
    "MixColor": 30,
    "ColorRamp": 31,
    "HueSaturation": 32,
    "InvertColor": 33,
    "BrightContrast": 34,
    "Mapping": 40,
    "Bump": 41,
    "NormalMap": 42,
    "Math": 50,
    "MapRange": 51,
    "SeparateColor": 52,
    "CombineColor": 53,
    "RgbToBw": 54,
    "VectorMath": 55,
    "SeparateXyz": 56,
    "CombineXyz": 57,
    "MixValue": 58,
}

_IYM_MATH_OPS = {
    "ABS": "ABSOLUTE",
    "MIN": "MINIMUM",
    "MAX": "MAXIMUM",
    "GREATERTHAN": "GREATER_THAN",
    "LESSTHAN": "LESS_THAN",
    "PINGPONG": "PINGPONG",
    "SMOOTHMIN": "SMOOTH_MIN",
    "SMOOTHMAX": "SMOOTH_MAX",
    "MODULO": "MODULO",
    "POWER": "POWER",
    "SUBTRACT": "SUBTRACT",
    "MULTIPLY": "MULTIPLY",
    "DIVIDE": "DIVIDE",
    "ADD": "ADD",
    "SINE": "SINE",
    "COSINE": "COSINE",
}

_IYM_VMATH_OPS = {
    "ADD": "ADD",
    "SUBTRACT": "SUBTRACT",
    "MULTIPLY": "MULTIPLY",
    "DIVIDE": "DIVIDE",
    "CROSS": "CROSS_PRODUCT",
    "DOT": "DOT_PRODUCT",
    "NORMALIZE": "NORMALIZE",
    "LENGTH": "LENGTH",
    "DISTANCE": "DISTANCE",
    "SCALE": "SCALE",
    "REFLECT": "REFLECT",
    "PROJECT": "PROJECT",
    "SNAP": "SNAP",
    "MODULO": "MODULO",
    "ABSOLUTE": "ABSOLUTE",
    "MINIMUM": "MINIMUM",
    "MAXIMUM": "MAXIMUM",
    "SINE": "SINE",
    "COSINE": "COSINE",
    "FLOOR": "FLOOR",
    "FRACTION": "FRACTION",
}

_IYM_NOISE_TYPES = {
    "FBM": "FBM",
    "MULTIFRACTAL": "MULTIFRACTAL",
    "RIDGED": "RIDGED_MULTIFRACTAL",
    "RIDGEDMULTIFRACTAL": "RIDGED_MULTIFRACTAL",
}

_IYM_VORONOI_FEATURES = {
    "F1": "F1",
    "F2": "F2",
    "SMOOTHF1": "SMOOTH_F1",
}

_IYM_WAVE_TYPES = {"BANDS": "BANDS", "RINGS": "RINGS"}
_IYM_WAVE_PROFILES = {"SINE": "SIN", "SAW": "SAW", "TRIANGLE": "TRI"}
_IYM_GRADIENT_TYPES = {"LINEAR": "LINEAR", "SPHERICAL": "SPHERICAL", "RADIAL": "RADIAL"}
_IYM_BLEND_TYPES = {
    "MIX": "MIX",
    "MULTIPLY": "MULTIPLY",
    "ADD": "ADD",
    "SUBTRACT": "SUBTRACT",
    "SCREEN": "SCREEN",
    "OVERLAY": "OVERLAY",
}
_IYM_RAMP_INTERP = {"LINEAR": "LINEAR", "CONSTANT": "CONSTANT"}


def _iy_finite(value, default=None):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return default
    number = float(value)
    return number if math.isfinite(number) else default


def _iy_int(value, default=None):
    if isinstance(value, bool):
        return default
    if isinstance(value, int):
        return value
    if isinstance(value, float) and math.isfinite(value) and value.is_integer():
        return int(value)
    return default


def _iy_bool(value, default=False):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return value != 0
    return default


def _iy_field(obj, *names):
    for name in names:
        if name in obj:
            return obj[name]
    lowered = {str(k).lower(): v for k, v in obj.items()}
    for name in names:
        key = name.lower()
        if key in lowered:
            return lowered[key]
    return None


def _iy_dict(value):
    return value if isinstance(value, dict) else {}


def _iy_color(value, default=(1.0, 1.0, 1.0, 1.0)):
    if not isinstance(value, (list, tuple)) or len(value) < 3:
        return default
    out = [0.0, 0.0, 0.0, 1.0]
    for i in range(min(4, len(value))):
        out[i] = _iy_finite(value[i], default[i])
    return tuple(out)


def _iy_socket(collection, key):
    if isinstance(key, int):
        return collection[key]
    if not isinstance(key, str) or not key:
        return None
    sock = collection.get(key)
    if sock is not None:
        return sock
    for sock in collection:
        if sock.identifier == key:
            return sock
    norm = key.replace(" ", "").replace("_", "").lower()
    for sock in collection:
        if sock.name.replace(" ", "").replace("_", "").lower() == norm:
            return sock
    return None


def _iy_input_socket(node, spec, name):
    mapped = spec["in"].get(name, name)
    if mapped is None:
        return None
    return _iy_socket(node.inputs, mapped)


def _iy_output_socket(node, spec, name):
    mapped = spec["out"].get(name, name)
    if mapped is None:
        return None
    return _iy_socket(node.outputs, mapped)


def _iy_enum_name(value, table, default):
    if isinstance(value, str):
        key = value.replace(" ", "").replace("_", "").replace("-", "").upper()
        return table.get(key, default)
    return default


def _iy_resolve_type(value):
    if isinstance(value, str):
        text = value.strip()
        for name, tid in _IYM_TYPE_NAMES.items():
            if name.lower() == text.lower():
                return tid
        if text.lstrip("-").isdigit():
            return _iy_int(int(text), None)
        return None
    return _iy_int(value, None)


def _iy_validate(graph):
    if not isinstance(graph, dict):
        return None
    raw_nodes = _iy_field(graph, "Nodes", "nodes")
    if not isinstance(raw_nodes, list) or not raw_nodes or len(raw_nodes) > _IYM_MAX_NODES:
        return None
    raw_links = _iy_field(graph, "Links", "links")
    if raw_links is None:
        raw_links = []
    if not isinstance(raw_links, list) or len(raw_links) > _IYM_MAX_LINKS:
        return None
    nodes = {}
    order = []
    for raw in raw_nodes:
        if not isinstance(raw, dict):
            return None
        node_id = _iy_int(_iy_field(raw, "Id", "id"), None)
        if node_id is None or node_id in nodes:
            return None
        tid = _iy_resolve_type(_iy_field(raw, "Type", "type"))
        if tid is None:
            # Unknown/unsupported node type: allowlist drops it, but reject bogus.
            if _iy_field(raw, "Type", "type") is None:
                return None
            continue
        spec = _IYM_NODE_TYPES.get(tid)
        if spec is None:
            continue
        nodes[node_id] = {"raw": raw, "tid": tid, "spec": spec}
        order.append(node_id)
    if not nodes:
        return None
    if not any(entry["tid"] == 0 for entry in nodes.values()):
        return None
    if not any(entry["tid"] != 0 for entry in nodes.values()):
        return None
    links = []
    for raw in raw_links:
        if not isinstance(raw, dict):
            return None
        from_id = _iy_int(_iy_field(raw, "FromNodeId", "fromNodeId", "from_node_id"), None)
        to_id = _iy_int(_iy_field(raw, "ToNodeId", "toNodeId", "to_node_id"), None)
        from_sock = _iy_field(raw, "FromSocket", "fromSocket", "from_socket")
        to_sock = _iy_field(raw, "ToSocket", "toSocket", "to_socket")
        if from_id is None or to_id is None:
            return None
        if not isinstance(from_sock, str) or not isinstance(to_sock, str):
            return None
        if from_id not in nodes or to_id not in nodes or from_id == to_id:
            continue
        src_spec = nodes[from_id]["spec"]
        dst_spec = nodes[to_id]["spec"]
        if from_sock not in src_spec["out"] or to_sock not in dst_spec["in"]:
            continue
        if src_spec["out"][from_sock] is None or dst_spec["in"][to_sock] is None:
            continue
        links.append((from_id, from_sock, to_id, to_sock))
    if not any(
        nodes[to_id]["tid"] == 0 and to_sock == "Surface"
        for _, _, to_id, to_sock in links
    ):
        return None
    return {"nodes": nodes, "order": order, "links": links}


def _iy_apply_ramp(node, raw_stops):
    if not isinstance(raw_stops, list):
        return
    stops = []
    for stop in raw_stops[:_IYM_MAX_RAMP_STOPS]:
        if not isinstance(stop, dict):
            continue
        pos = _iy_finite(_iy_field(stop, "Position", "position"), 0.0)
        pos = max(0.0, min(1.0, pos))
        col = tuple(max(0.0, min(1.0, c)) for c in _iy_color(_iy_field(stop, "Color", "color")))
        stops.append((pos, col))
    if not stops:
        return
    stops.sort(key=lambda item: item[0])
    elements = node.color_ramp.elements
    while len(elements) > 1:
        elements.remove(elements[-1])
    elements[0].position = stops[0][0]
    elements[0].color = stops[0][1]
    for pos, col in stops[1:]:
        element = elements.new(pos)
        element.color = col


def _iy_load_image(bpy, file_path, root):
    if not isinstance(file_path, str):
        return None
    text = file_path.strip().replace("\\", "/")
    if not text or len(text) > _IYM_MAX_PATH:
        return None
    try:
        path = Path(text)
        if not path.is_absolute():
            base = Path(root) if root is not None else Path(".")
            path = base / path
        path = path.resolve()
        if not path.is_file():
            return None
        return bpy.data.images.load(str(path), check_existing=True)
    except Exception:
        return None


def _iy_apply_node_params(bpy, node, tid, raw, root):
    floats = _iy_dict(_iy_field(raw, "FloatParams", "floatParams", "float_params"))
    colors = _iy_dict(_iy_field(raw, "ColorParams", "colorParams", "color_params"))
    strings = _iy_dict(_iy_field(raw, "StringParams", "stringParams", "string_params"))
    bools = _iy_dict(_iy_field(raw, "BoolParams", "boolParams", "bool_params"))
    spec = _IYM_NODE_TYPES[tid]

    # String/enum properties first (data_type / ramp interpolation affect setup).
    if tid in (20, 27):
        image = _iy_load_image(bpy, _iy_field(strings, "FilePath", "filePath"), root)
        if image is not None:
            node.image = image
            space = _iy_field(strings, "ColorSpace", "colorSpace")
            if isinstance(space, str) and space.strip():
                try:
                    image.colorspace_settings.name = space.strip()
                except Exception:
                    pass
    elif tid == 21:
        dim = _iy_field(strings, "Dimension", "dimension")
        if isinstance(dim, str) and dim.strip().upper() in ("2D", "3D"):
            node.noise_dimensions = dim.strip().upper()
        ntype = _iy_field(strings, "NoiseType", "noiseType")
        if isinstance(ntype, str):
            node.noise_type = _iy_enum_name(ntype, _IYM_NOISE_TYPES, node.noise_type)
    elif tid == 22:
        feature = _iy_field(strings, "Feature", "feature")
        if isinstance(feature, str):
            node.feature = _iy_enum_name(feature, _IYM_VORONOI_FEATURES, node.feature)
    elif tid == 24:
        wave = _iy_field(strings, "WaveType", "waveType")
        if isinstance(wave, str):
            node.wave_type = _iy_enum_name(wave, _IYM_WAVE_TYPES, node.wave_type)
        profile = _iy_field(strings, "Profile", "profile")
        if isinstance(profile, str):
            node.wave_profile = _iy_enum_name(profile, _IYM_WAVE_PROFILES, node.wave_profile)
    elif tid == 25:
        gtype = _iy_field(strings, "GradientType", "gradientType")
        if isinstance(gtype, str):
            node.gradient_type = _iy_enum_name(gtype, _IYM_GRADIENT_TYPES, node.gradient_type)
    elif tid == 30:
        blend = _iy_field(strings, "BlendType", "blendType")
        if isinstance(blend, str):
            node.blend_type = _iy_enum_name(blend, _IYM_BLEND_TYPES, node.blend_type)
    elif tid == 31:
        interp = _iy_field(strings, "Interpolation", "interpolation")
        if isinstance(interp, str):
            node.color_ramp.interpolation = _iy_enum_name(interp, _IYM_RAMP_INTERP, node.color_ramp.interpolation)
        _iy_apply_ramp(node, _iy_field(raw, "RampStops", "rampStops", "ramp_stops"))
    elif tid == 50:
        op = _iy_field(strings, "Operation", "operation")
        if isinstance(op, str):
            node.operation = _iy_enum_name(op, _IYM_MATH_OPS, node.operation)
    elif tid == 55:
        op = _iy_field(strings, "Operation", "operation")
        if isinstance(op, str):
            node.operation = _iy_enum_name(op, _IYM_VMATH_OPS, node.operation)
    elif tid == 58:
        dtype = _iy_field(strings, "DataType", "dataType")
        if isinstance(dtype, str):
            node.data_type = "VECTOR" if dtype.strip().upper() == "VECTOR" else "FLOAT"

    # Bool properties.
    if tid == 21:
        if "Normalize" in bools or "normalize" in bools:
            node.normalize = _iy_bool(_iy_field(bools, "Normalize", "normalize"), node.normalize)
    elif tid == 30:
        if "Clamp" in bools or "clamp" in bools:
            node.use_clamp = _iy_bool(_iy_field(bools, "Clamp", "clamp"), node.use_clamp)
    elif tid == 50:
        if "Clamp" in bools or "clamp" in bools:
            node.use_clamp = _iy_bool(_iy_field(bools, "Clamp", "clamp"), node.use_clamp)
    elif tid == 51:
        if "Clamp" in bools or "clamp" in bools:
            node.clamp = _iy_bool(_iy_field(bools, "Clamp", "clamp"), node.clamp)
    elif tid == 41:
        if "Invert" in bools or "invert" in bools:
            node.invert = _iy_bool(_iy_field(bools, "Invert", "invert"), node.invert)
    elif tid == 16:
        if "Inside" in bools or "inside" in bools:
            node.inside = _iy_bool(_iy_field(bools, "Inside", "inside"), node.inside)
        if "OnlyLocal" in bools or "onlyLocal" in bools:
            node.only_local = _iy_bool(_iy_field(bools, "OnlyLocal", "onlyLocal"), node.only_local)
    elif tid == 17:
        if "PixelSize" in bools or "pixelSize" in bools:
            node.use_pixel_size = _iy_bool(_iy_field(bools, "PixelSize", "pixelSize"), node.use_pixel_size)
    elif tid == 58:
        if "ClampFactor" in bools or "clampFactor" in bools:
            if hasattr(node, "clamp_factor"):
                node.clamp_factor = _iy_bool(_iy_field(bools, "ClampFactor", "clampFactor"), node.clamp_factor)

    # Float parameters.
    if tid == 40:
        def _num(names, default):
            return _iy_finite(_iy_field(floats, *names), default)

        loc = [_num(("LocX", "locX"), 0.0), _num(("LocY", "locY"), 0.0), _num(("LocZ", "locZ"), 0.0)]
        rot = [0.0, 0.0, math.radians(_num(("RotZ", "rotZ"), 0.0))]
        scale = [_num(("ScaleX", "scaleX"), 1.0), _num(("ScaleY", "scaleY"), 1.0), _num(("ScaleZ", "scaleZ"), 1.0)]
        for name, vec in (("Location", loc), ("Rotation", rot), ("Scale", scale)):
            sock = _iy_socket(node.inputs, name)
            if sock is not None:
                sock.default_value = vec
    elif tid == 11:
        value = _iy_finite(_iy_field(floats, "Value", "value"), 0.5)
        sock = _iy_socket(node.outputs, "Value")
        if sock is not None:
            sock.default_value = value
    else:
        for key, value in list(floats.items())[:_IYM_MAX_PARAMS]:
            number = _iy_finite(value)
            if number is None:
                continue
            sock = _iy_input_socket(node, spec, key)
            if sock is not None:
                try:
                    sock.default_value = number
                except Exception:
                    pass

    # Color parameters.
    if tid == 12:
        col = _iy_color(_iy_field(colors, "Color", "color"))
        sock = _iy_socket(node.outputs, "Color")
        if sock is not None:
            sock.default_value = col
    else:
        for key, value in list(colors.items())[:_IYM_MAX_PARAMS]:
            col = _iy_color(value)
            sock = _iy_input_socket(node, spec, key)
            if sock is not None:
                try:
                    sock.default_value = col
                except Exception:
                    pass


def _iy_would_cycle(adjacency, src, dst):
    stack = [dst]
    seen = set()
    while stack:
        cur = stack.pop()
        if cur == src:
            return True
        if cur in seen:
            continue
        seen.add(cur)
        stack.extend(adjacency.get(cur, ()))
    return False


def iy_material(mat, graph, root):
    """Apply an upstream MaterialNodeGraph dict to a Blender material.

    Returns True when the graph replaced the node tree, False when the graph is
    invalid/empty/unsupported and the existing material is left untouched.
    """
    plan = _iy_validate(graph)
    if plan is None or mat is None:
        return False
    import bpy

    try:
        mat.use_nodes = True
        tree = mat.node_tree
        if tree is None:
            return False
    except Exception:
        return False

    try:
        for node in list(tree.nodes):
            tree.nodes.remove(node)
    except Exception:
        return False

    nodes_by_id = {}
    for node_id in plan["order"]:
        entry = plan["nodes"][node_id]
        tid = entry["tid"]
        raw = entry["raw"]
        spec = _IYM_NODE_TYPES[tid]
        try:
            node = tree.nodes.new(spec["bl"])
        except Exception:
            continue
        nodes_by_id[node_id] = node
        x = _iy_finite(_iy_field(raw, "X", "x"), 0.0)
        y = _iy_finite(_iy_field(raw, "Y", "y"), 0.0)
        node.location = (x, y)
        if tid == 27:
            node.label = "Layer Texture"
            node['iy_layer'] = int(raw.get('FloatParams',{}).get('Layer',0))
        if tid == 13:
            scene = bpy.context.scene
            node.operation = 'MULTIPLY_ADD'
            node.inputs[1].default_value = 1
            # Key the raw frame rather than installing a scripted driver.
            for tick in (scene.frame_start,scene.frame_end):
                node.inputs[0].default_value = tick
                node.inputs[0].keyframe_insert(data_path='default_value',frame=tick)
            action = tree.animation_data.action
            path = node.inputs[0].path_from_id('default_value')
            for layer in action.layers:
                for strip in layer.strips:
                    bag = strip.channelbag(tree.animation_data.action_slot)
                    if bag:
                        for fcurve in bag.fcurves:
                            if fcurve.data_path == path:
                                for keyframe in fcurve.keyframe_points:
                                    keyframe.interpolation = 'LINEAR'
        try:
            _iy_apply_node_params(bpy, node, tid, raw, root)
        except Exception:
            pass

    adjacency = {}
    for from_id, from_sock, to_id, to_sock in plan["links"]:
        src_node = nodes_by_id.get(from_id)
        dst_node = nodes_by_id.get(to_id)
        if src_node is None or dst_node is None:
            continue
        src_entry = plan["nodes"][from_id]
        dst_entry = plan["nodes"][to_id]
        out_sock = _iy_output_socket(src_node, src_entry["spec"], from_sock)
        if src_entry['tid'] == 13:
            out_sock = src_node.outputs[0]
            if from_sock != 'Frame':
                scene = bpy.context.scene
                scale = tree.nodes.new('ShaderNodeMath')
                scale.operation = 'DIVIDE'
                scale.inputs[1].default_value = (max(1,scene.frame_end-scene.frame_start) if from_sock=='Progress'
                                                  else scene.render.fps/scene.render.fps_base)
                tree.links.new(out_sock,scale.inputs[0])
                out_sock = scale.outputs[0]
        in_sock = _iy_input_socket(dst_node, dst_entry["spec"], to_sock)
        if out_sock is None or in_sock is None:
            continue
        if _iy_would_cycle(adjacency, from_id, to_id):
            continue
        try:
            # Upstream permits Color/Float directly to MaterialOutput.Surface
            # (implicit emission); Blender needs an Emission shader in between.
            if dst_entry["tid"] == 0 and to_sock == "Surface" and out_sock.type != "SHADER":
                emit = tree.nodes.new("ShaderNodeEmission")
                emit.location = (dst_node.location.x - 220.0, dst_node.location.y)
                tree.links.new(out_sock, emit.inputs["Color"])
                tree.links.new(emit.outputs["Emission"], in_sock)
            else:
                tree.links.new(out_sock, in_sock)
        except Exception:
            continue
        adjacency.setdefault(from_id, set()).add(to_id)

    return len(nodes_by_id) > 0
