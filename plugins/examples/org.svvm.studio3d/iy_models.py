"""Iyahon D3D model / primitive shape parameters -> SVVM Studio item dicts.

Pure Python (no bpy import). Uses the host-provided iy_value(obj, key, default,
frame) and iy_color(value) helpers. Returned items are consumed by items.py.
"""

import json
import math
from pathlib import Path

_IYM_SHAPE_KINDS = {
    10: "cube",
    11: "uv_sphere",
    12: "ico_sphere",
    13: "circle",
    14: "cylinder",
    15: "cone",
    16: "torus",
    17: "bezier",
    18: "noise3d",
}

_IYM_INTERP = {0: "cubic", 1: "quadratic", 2: "catmull_rom", 3: "linear"}
_IYM_LINE_STYLE = {0: "tube", 1: "ribbon"}
_IYM_CAP = {0: "flat", 1: "round", 2: "cone", 3: "none"}


def _iym_norm_key(key):
    return str(key).replace("_", "").replace("-", "").replace(" ", "").lower()


def _iym_find_key(mapping, key):
    if not isinstance(mapping, dict):
        return None
    if key in mapping:
        return key
    target = _iym_norm_key(key)
    for candidate in mapping:
        if _iym_norm_key(candidate) == target:
            return candidate
    return None


def _iym_raw(obj, key, default=None):
    if obj is None:
        return default
    if isinstance(obj, dict):
        actual = _iym_find_key(obj, key)
        return obj[actual] if actual is not None else default
    if hasattr(obj, key):
        return getattr(obj, key)
    target = _iym_norm_key(key)
    for name in dir(obj):
        if not name.startswith("_") and _iym_norm_key(name) == target:
            try:
                return getattr(obj, name)
            except Exception:
                pass
    return default


def _iym_has(obj, key):
    if obj is None:
        return False
    if isinstance(obj, dict):
        return _iym_find_key(obj, key) is not None
    return _iym_raw(obj, key, _IYM_MISSING) is not _IYM_MISSING


_IYM_MISSING = object()


def _iym_params(shape):
    """Unwrap a common parameters container while keeping clip metadata outer."""
    if isinstance(shape, dict):
        top_markers = ("FilePath", "EmbeddedMeshData", "ShapeKind", "ModelScale", "Segments", "BaseColor", "NormalizeSize")
        if not any(_iym_find_key(shape, marker) is not None for marker in top_markers):
            for wrapper in ("parameters", "params", "parameter", "shape", "value", "data"):
                actual = _iym_find_key(shape, wrapper)
                inner = shape.get(actual) if actual is not None else None
                if isinstance(inner, dict):
                    return inner
    return shape


def _iym_get(params, key, default, frame):
    if params is None:
        return default
    if isinstance(params, dict):
        actual = _iym_find_key(params, key)
        if actual is None:
            return default
        key = actual
    elif not _iym_has(params, key):
        return default
    return iy_value(params, key, default, frame)




def _iym_float(value, default):
    if isinstance(value, bool) or value is None:
        return float(default)
    try:
        result = float(value)
    except (TypeError, ValueError):
        return float(default)
    return result if math.isfinite(result) else float(default)


def _iym_bool(value, default=False):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)):
        return value != 0
    if isinstance(value, str):
        text = value.strip().lower()
        if text in ("true", "1", "yes", "on"):
            return True
        if text in ("false", "0", "no", "off", ""):
            return False
    return bool(default)


def _iym_int(value, default, low, high):
    number = int(round(_iym_float(value, default)))
    return max(low, min(high, number))


def _iym_clamp(value, low, high):
    return max(low, min(high, value))


def _iym_color(value, default_rgba):
    if value is None or value == "":
        return default_rgba
    try:
        result = iy_color(value)
    except Exception:
        return default_rgba
    if not isinstance(result, str) or len(result) != 9 or not result.startswith("#"):
        return default_rgba
    try:
        int(result[1:], 16)
    except ValueError:
        return default_rgba
    return result.lower()


def _iym_enum(value, table, strings, default):
    if isinstance(value, bool) or value is None:
        return default
    if isinstance(value, (int, float)):
        return table.get(int(round(value)), default)
    text = str(value).strip()
    if not text:
        return default
    try:
        return table.get(int(text), default)
    except ValueError:
        pass
    norm = _iym_norm_key(text)
    for name, result in strings.items():
        if norm == name:
            return result
    for needle, result in (
        ("uvsphere", "uv_sphere"), ("ico", "ico_sphere"), ("circle", "circle"),
        ("cylinder", "cylinder"), ("cone", "cone"), ("torus", "torus"),
        ("bezier", "bezier"), ("noise", "noise3d"), ("cube", "cube"),
    ):
        if needle in norm:
            return result
    if "uv球" in text:
        return "uv_sphere"
    if "ico球" in text or "ico" in text.lower():
        return "ico_sphere"
    if "円柱" in text:
        return "cylinder"
    if "円錐" in text:
        return "cone"
    if "トーラス" in text:
        return "torus"
    if "円" in text:
        return "circle"
    if "立方体" in text:
        return "cube"
    if "ベジェ" in text:
        return "bezier"
    if "ノイズ" in text:
        return "noise3d"
    return default


def _iym_shape_kind(value):
    strings = {
        "cube": "cube", "uvsphere": "uv_sphere", "icosphere": "ico_sphere",
        "circle": "circle", "cylinder": "cylinder", "cone": "cone",
        "torus": "torus", "beziercurve": "bezier", "bezier": "bezier",
        "noise3d": "noise3d", "3dnoise": "noise3d",
    }
    return _iym_enum(value, _IYM_SHAPE_KINDS, strings, "cube")


def _iym_interp(value):
    strings = {
        "cubicbezier": "cubic", "cubic": "cubic",
        "quadraticbezier": "quadratic", "quadratic": "quadratic",
        "catmullrom": "catmull_rom", "smooth": "catmull_rom",
        "linear": "linear", "polyline": "linear",
    }
    return _iym_enum(value, _IYM_INTERP, strings, "cubic")


def _iym_line_style(value):
    strings = {"tube3d": "tube", "tube": "tube", "flatribbon": "ribbon", "ribbon": "ribbon", "flat": "ribbon"}
    return _iym_enum(value, _IYM_LINE_STYLE, strings, "tube")


def _iym_cap(value):
    strings = {"flat": "flat", "round": "round", "cone": "cone", "none": "none"}
    return _iym_enum(value, _IYM_CAP, strings, "flat")


def _iym_detect(shape, params, frame):
    for obj in (shape, params):
        for key in ("shape_plugin", "ShapePlugin", "plugin", "Plugin", "shape_type",
                    "ShapeType", "parameter_type", "ParameterType", "type", "Type", "kind", "Kind"):
            raw = _iym_raw(obj, key, None)
            if isinstance(raw, str):
                text = raw.lower()
                if "primitive" in text or "d3d11 図形" in text or "d3d11図形" in raw:
                    return "primitive"
                if "model" in text or "d3d11 3dモデル" in text or "3dモデル" in raw:
                    return "model"
    if _iym_has(params, "ShapeKind"):
        return "primitive"
    if any(_iym_has(params, key) for key in ("FilePath", "EmbeddedMeshData", "NormalizeSize", "UnitScale", "VmdFilePath", "CustomRigData")):
        return "model"
    if any(_iym_has(params, key) for key in ("Segments", "Rings", "Subdivisions", "TubeRadius", "BezierCurveData")):
        return "primitive"
    return "primitive"


def _iym_parse_parts(raw):
    if not raw:
        return None
    data = raw
    if isinstance(raw, str):
        text = raw.strip()
        if not text:
            return None
        if text.startswith("IPRT1:"):
            text = text[6:]
        try:
            data = json.loads(text)
        except (ValueError, TypeError):
            return None
    if not isinstance(data, dict):
        return None
    hidden = []
    for value in data.get("h") or []:
        if isinstance(value, str) and value.strip():
            hidden.append(value)
    renamed = {}
    for key, value in (data.get("r") or {}).items():
        if isinstance(key, str) and key.strip() and isinstance(value, str) and value.strip():
            renamed[key] = value
    transforms = {}
    for key, value in (data.get("t") or {}).items():
        if not isinstance(key, str) or not key.strip() or not isinstance(value, (list, tuple)) or len(value) < 9:
            continue
        try:
            numbers = [float(v) for v in value[:9]]
        except (TypeError, ValueError):
            continue
        if all(math.isfinite(v) for v in numbers):
            transforms[key] = numbers
    if not hidden and not renamed and not transforms:
        return None
    return {"hidden": hidden, "renamed": renamed, "transforms": transforms}


def _iym_parse_modifiers(raw):
    if not raw:
        return None
    data = raw
    if isinstance(raw, str):
        text = raw.strip()
        if not text:
            return None
        if text.startswith("IMOD1:"):
            text = text[6:]
        try:
            data = json.loads(text)
        except (ValueError, TypeError):
            return None
    items = data.get("Items") if isinstance(data, dict) else data
    if not isinstance(items, list):
        return None
    result = []
    for entry in items:
        if not isinstance(entry, dict):
            continue
        if not _iym_bool(entry.get("Enabled", True), True):
            continue
        mtype = entry.get("Type", entry.get("type"))
        if isinstance(mtype, str):
            norm = _iym_norm_key(mtype)
            type_ids = {
                "mirror": 10, "solidify": 20, "boolean": 30, "array": 40,
                "triangulate": 45, "bevel": 50, "shrinkwrap": 60,
                "subdivisionsimple": 70, "subdivisioncatmullclark": 80,
                "simpledeform": 85, "displace": 90, "lattice": 95,
                "geometrynodes": 100,
            }
            mtype = type_ids.get(norm, 0)
        try:
            mtype = int(round(float(mtype)))
        except (TypeError, ValueError):
            continue
        name = entry.get("Name") or entry.get("name") or None
        if not isinstance(name, str) or not name:
            name = None
        spec = None
        if mtype == 10:
            spec = {
                "type": "MIRROR",
                "use_axis": [bool(entry.get("MirrorX", True)), bool(entry.get("MirrorY", False)), bool(entry.get("MirrorZ", False))],
                "use_bisect_axis": [bool(entry.get("MirrorBisectX", False)), bool(entry.get("MirrorBisectY", False)), bool(entry.get("MirrorBisectZ", False))],
                "use_bisect_flip_axis": [bool(entry.get("MirrorFlipX", False)), bool(entry.get("MirrorFlipY", False)), bool(entry.get("MirrorFlipZ", False))],
                "use_clip": bool(entry.get("MirrorClip", False)),
                "use_mirror_merge": bool(entry.get("MirrorMerge", True)),
                "merge_threshold": _iym_float(entry.get("MirrorMergeThreshold", 0.002), 0.002),
            }
        elif mtype == 20:
            spec = {
                "type": "SOLIDIFY",
                "thickness": _iym_float(entry.get("SolidifyThickness", 0.08), 0.08),
                "offset": _iym_float(entry.get("SolidifyOffset", -1.0), -1.0),
                "use_rim": bool(entry.get("SolidifyFillRim", True)),
                "use_rim_only": bool(entry.get("SolidifyOnlyRim", False)),
                "use_even_offset": bool(entry.get("SolidifyEvenThickness", True)),
                "use_flip_normals": bool(entry.get("SolidifyFlipNormals", False)),
                "material_offset": int(round(_iym_float(entry.get("SolidifyMaterialOffset", 0), 0))),
                "material_offset_rim": int(round(_iym_float(entry.get("SolidifyRimMaterialOffset", 0), 0))),
            }
        elif mtype == 40:
            spec = {
                "type": "ARRAY",
                "count": max(1, int(round(_iym_float(entry.get("ArrayCount", 3), 3)))),
                "use_relative_offset": bool(entry.get("ArrayUseRelativeOffset", True)),
                "relative_offset_displace": [
                    _iym_float(entry.get("ArrayRelX", 1.1), 1.1),
                    _iym_float(entry.get("ArrayRelY", 0.0), 0.0),
                    _iym_float(entry.get("ArrayRelZ", 0.0), 0.0),
                ],
                "use_constant_offset": bool(entry.get("ArrayUseConstantOffset", False)),
                "constant_offset_displace": [
                    _iym_float(entry.get("ArrayConstX", 0.0), 0.0),
                    _iym_float(entry.get("ArrayConstY", 0.0), 0.0),
                    _iym_float(entry.get("ArrayConstZ", 0.0), 0.0),
                ],
                "use_merge_vertices": bool(entry.get("ArrayMerge", False)),
                "merge_threshold": _iym_float(entry.get("ArrayMergeThreshold", 0.002), 0.002),
            }
        elif mtype == 45:
            quad = {0: "BEAUTY", 1: "FIXED", 2: "FIXED_ALTERNATE", 3: "SHORTEST_DIAGONAL", 4: "LONGEST_DIAGONAL"}
            ngon = {0: "BEAUTY", 1: "CLIP"}
            spec = {
                "type": "TRIANGULATE",
                "quad_method": quad.get(int(round(_iym_float(entry.get("TriangulateQuadMethod", 0), 0))), "BEAUTY"),
                "ngon_method": ngon.get(int(round(_iym_float(entry.get("TriangulateNgonMethod", 0), 0))), "BEAUTY"),
                "min_vertices": max(4, int(round(_iym_float(entry.get("TriangulateMinVertices", 4), 4)))),
                "keep_custom_normals": bool(entry.get("TriangulateKeepNormals", False)),
            }
        elif mtype == 50:
            spec = {
                "type": "BEVEL",
                "width": _iym_float(entry.get("BevelAmount", 0.08), 0.08),
                "segments": max(1, int(round(_iym_float(entry.get("BevelSegments", 2), 2)))),
                "limit_method": "ANGLE",
                "angle_limit": math.radians(_iym_float(entry.get("BevelAngleLimitDeg", 30.0), 30.0)),
                "profile": _iym_float(entry.get("BevelProfile", 0.5), 0.5),
                "use_clamp_overlap": bool(entry.get("BevelClampOverlap", True)),
                "affect": "EDGES",
            }
        elif mtype in (70, 80):
            spec = {
                "type": "SUBSURF",
                "subdivision_type": "SIMPLE" if mtype == 70 else "CATMULL_CLARK",
                "levels": max(0, int(round(_iym_float(entry.get("SubdivLevels", 1), 1)))),
                "render_levels": max(0, int(round(_iym_float(entry.get("SubdivLevels", 1), 1)))),
            }
        elif mtype == 85:
            modes = {0: "TWIST", 1: "BEND", 2: "TAPER", 3: "STRETCH"}
            axes = {0: "X", 1: "Y", 2: "Z"}
            mode = modes.get(int(round(_iym_float(entry.get("SimpleDeformMode", 0), 0))), "TWIST")
            spec = {
                "type": "SIMPLE_DEFORM",
                "deform_method": mode,
                "deform_axis": axes.get(int(round(_iym_float(entry.get("SimpleDeformAxis", 1), 1))), "Y"),
                "angle": math.radians(_iym_float(entry.get("SimpleDeformAngleDeg", 45.0), 45.0)),
                "factor": _iym_float(entry.get("SimpleDeformFactor", 0.5), 0.5),
            }
        elif mtype == 100:
            raw_graph = entry.get("GeometryNodesJson")
            if raw_graph is None:
                raw_graph = entry.get("geometryNodesJson")
            if raw_graph is None:
                raw_graph = entry.get("Graph")
            if raw_graph is None:
                raw_graph = entry.get("graph", "")
            spec = {"type": "NODES", "graph": raw_graph}
        if spec is not None:
            if name is not None:
                spec["name"] = name
            result.append(spec)
    return result or None


def _iym_default_bezier_points():
    pts = [
        {"x": -160.0, "y": 35.0, "z": 0.0, "size": 18.0},
        {"x": 0.0, "y": -65.0, "z": 55.0, "size": 24.0},
        {"x": 160.0, "y": 35.0, "z": 0.0, "size": 18.0},
    ]
    count = len(pts)
    for i, pt in enumerate(pts):
        prev = pts[max(0, i - 1)]
        nxt = pts[min(count - 1, i + 1)]
        if i == 0:
            direction = (nxt["x"] - pt["x"], nxt["y"] - pt["y"], nxt["z"] - pt["z"])
        elif i == count - 1:
            direction = (pt["x"] - prev["x"], pt["y"] - prev["y"], pt["z"] - prev["z"])
        else:
            direction = (nxt["x"] - prev["x"], nxt["y"] - prev["y"], nxt["z"] - prev["z"])
        length = math.sqrt(sum(c * c for c in direction))
        if length < 1e-3:
            direction, length = (1.0, 0.0, 0.0), 1.0
        direction = tuple(c / length for c in direction)
        len_in = max(15.0, math.dist((pt["x"], pt["y"], pt["z"]), (prev["x"], prev["y"], prev["z"])) * 0.30) if i > 0 else 40.0
        len_out = max(15.0, math.dist((nxt["x"], nxt["y"], nxt["z"]), (pt["x"], pt["y"], pt["z"])) * 0.30) if i < count - 1 else 40.0
        pt["handle_in"] = [-c * len_in for c in direction]
        pt["handle_out"] = [c * len_out for c in direction]
    return pts


def _iym_bezier_points(raw):
    data = raw
    if isinstance(raw, str):
        if not raw.strip():
            return _iym_default_bezier_points()
        try:
            data = json.loads(raw)
        except (ValueError, TypeError):
            return _iym_default_bezier_points()
    if not isinstance(data, dict):
        return _iym_default_bezier_points()
    points = data.get("Points", data.get("points"))
    if not isinstance(points, list) or not points:
        return _iym_default_bezier_points()
    result = []
    for entry in points:
        if not isinstance(entry, dict):
            continue
        result.append({
            "x": _iym_float(entry.get("X", entry.get("x", 0.0)), 0.0),
            "y": _iym_float(entry.get("Y", entry.get("y", 0.0)), 0.0),
            "z": _iym_float(entry.get("Z", entry.get("z", 0.0)), 0.0),
            "size": max(0.25, _iym_float(entry.get("Size", entry.get("size", 18.0)), 18.0)),
            "handle_in": [
                _iym_float(entry.get("HandleInX", entry.get("handleInX", 0.0)), 0.0),
                _iym_float(entry.get("HandleInY", entry.get("handleInY", 0.0)), 0.0),
                _iym_float(entry.get("HandleInZ", entry.get("handleInZ", 0.0)), 0.0),
            ],
            "handle_out": [
                _iym_float(entry.get("HandleOutX", entry.get("handleOutX", 0.0)), 0.0),
                _iym_float(entry.get("HandleOutY", entry.get("handleOutY", 0.0)), 0.0),
                _iym_float(entry.get("HandleOutZ", entry.get("handleOutZ", 0.0)), 0.0),
            ],
            "tilt": _iym_float(entry.get("TiltDeg", entry.get("tiltDeg", 0.0)), 0.0),
            "auto_smooth": _iym_bool(entry.get("AutoSmooth", entry.get("autoSmooth", True)), True),
        })
    return result or _iym_default_bezier_points()


def _iym_texture(shape, params, root_path):
    for obj in (shape, params):
        for key in ("texture", "Texture", "TexturePath", "texture_path"):
            raw = _iym_raw(obj, key, None)
            if isinstance(raw, str) and raw.strip():
                path = Path(raw.strip()).expanduser()
                if not path.is_absolute():
                    path = root_path / path
                return str(path.resolve())
    return None


def _iym_name(shape, fallback):
    for key in ("name", "Name", "item_name", "ItemName"):
        raw = _iym_raw(shape, key, None)
        if isinstance(raw, str) and raw.strip():
            return raw.strip()
    return fallback


def _iym_common_transform(params, frame, shape_kind):
    master = _iym_float(_iym_get(params, "ModelScale", 100.0, frame), 100.0) / 100.0
    sx = _iym_float(_iym_get(params, "ScaleX", 100.0, frame), 100.0) / 100.0
    sy = _iym_float(_iym_get(params, "ScaleY", 100.0, frame), 100.0) / 100.0
    sz = _iym_float(_iym_get(params, "ScaleZ", 100.0, frame), 100.0) / 100.0
    # Upstream applies Y flip for its D3D Y-down frame; the studio is Y-up.
    rot = [
        -_iym_float(_iym_get(params, "LocalRotX", 0.0, frame), 0.0),
        _iym_float(_iym_get(params, "LocalRotY", 0.0, frame), 0.0),
        -_iym_float(_iym_get(params, "LocalRotZ", 0.0, frame), 0.0),
    ]
    ground = _iym_bool(_iym_get(params, "GroundToOrigin", False, frame), False)
    if shape_kind == "bezier":
        base = 0.01  # EffectiveUnitScale = 1 px, then 100 px per Blender unit
        normalize = False
        unit_scale = 1.0
    else:
        base = 3.0   # NormalizeSize true: parsed scale 1.5 * baseScale 200 px / 100
        normalize = _iym_bool(_iym_get(params, "NormalizeSize", True, frame), True)
        unit_scale = _iym_float(_iym_get(params, "UnitScale", 100.0, frame), 100.0)
    return master, sx, sy, sz, rot, ground, base, normalize, unit_scale


def _iym_decode_embedded(params, frame):
    raw = _iym_get(params, "EmbeddedMeshData", "", frame)
    if not isinstance(raw, str) or not raw.strip():
        return None
    decode = globals().get("iy_mesh_decode")
    if decode is None:
        raise ValueError("EmbeddedMeshData decoder is unavailable")
    return decode(raw)


def _iym_model_item(shape, params, frame, root_path):
    raw_path = _iym_get(params, "FilePath", "", frame)
    raw_embedded = _iym_get(params, "EmbeddedMeshData", "", frame)
    embedded = None
    if isinstance(raw_embedded, str) and raw_embedded.strip():
        try:
            embedded = _iym_decode_embedded(params, frame)
        except ValueError:
            if not isinstance(raw_path, str) or not raw_path.strip():
                raise
    path = None
    if isinstance(raw_path, str) and raw_path.strip():
        candidate = Path(raw_path.strip()).expanduser()
        if not candidate.is_absolute():
            candidate = root_path / candidate
        candidate = candidate.resolve()
        if embedded is None or candidate.is_file():
            path = candidate
    if embedded is None and path is None:
        raise ValueError("D3D model shape has empty FilePath")

    master, sx, sy, sz, rot, ground, base, normalize, unit_scale = _iym_common_transform(params, frame, "model")
    tint = _iym_color(_iym_get(params, "TintColor", "#FFFFFFFF", frame), "#ffffffff")
    override = _iym_bool(_iym_get(params, "OverrideMaterial", False, frame), False)
    metallic = _iym_clamp(_iym_float(_iym_get(params, "Metallic", 0.0, frame), 0.0), 0.0, 1.0)
    roughness = _iym_clamp(_iym_float(_iym_get(params, "Roughness", 0.5, frame), 0.5), 0.04, 1.0)
    emissive = max(0.0, _iym_float(_iym_get(params, "EmissiveIntensity", 1.0, frame), 1.0))
    cull = _iym_bool(_iym_get(params, "CullBackface", False, frame), False)
    parts = _iym_parse_parts(_iym_get(params, "PartVisibilityData", "", frame))
    mods = _iym_parse_modifiers(_iym_get(params, "ModifierStackData", "", frame))
    texture = _iym_texture(shape, params, root_path)

    item = {
        "type": "model",
        "name": _iym_name(shape, "model"),
        "location": [0.0, 0.0, 0.0],
        "rotation": rot,
        "scale": [master * sx, master * sy, master * sz],
        "model_fit": "normalize" if normalize else "unit",
        "normalize_size": normalize,
        "unit_scale": unit_scale,
        "ground_to_origin": ground,
        "tint": tint,
        "material_override": override,
        "metallic": metallic,
        "roughness": roughness,
        "emissive_intensity": emissive,
        "cull_backface": cull,
    }
    if path is not None:
        item["path"] = str(path)
    if embedded is not None:
        item["embedded_mesh"] = embedded
    if texture:
        item["texture"] = texture
    if parts:
        item["part_visibility"] = parts
    if mods:
        item["modifiers"] = mods
    return item


def _iym_primitive_embedded_item(shape, params, frame, kind, embedded):
    master, sx, sy, sz, rot, ground, _base, _normalize, _unit = _iym_common_transform(params, frame, kind)
    normalize = kind != "bezier"
    unit_scale = 1.0 if kind == "bezier" else 100.0
    cull = _iym_bool(_iym_get(params, "CullBackface", False, frame), False)
    parts = _iym_parse_parts(_iym_get(params, "PartVisibilityData", "", frame))
    mods = _iym_parse_modifiers(_iym_get(params, "ModifierStackData", "", frame))
    item = {
        "type": "model",
        "name": _iym_name(shape, kind),
        "embedded_mesh": embedded,
        "location": [0.0, 0.0, 0.0],
        "rotation": rot,
        "scale": [master * sx, master * sy, master * sz],
        "model_fit": "normalize" if normalize else "unit",
        "normalize_size": normalize,
        "unit_scale": unit_scale,
        "ground_to_origin": ground,
        "cull_backface": cull,
    }
    if parts:
        item["part_visibility"] = parts
    if mods:
        item["modifiers"] = mods
    return item


def _iym_primitive_item(shape, params, frame, root_path):
    kind = _iym_shape_kind(_iym_get(params, "ShapeKind", 10, frame))
    raw_embedded = _iym_get(params, "EmbeddedMeshData", "", frame)
    if isinstance(raw_embedded, str) and raw_embedded.strip():
        return _iym_primitive_embedded_item(shape, params, frame, kind, _iym_decode_embedded(params, frame))
    master, sx, sy, sz, rot, ground, base, normalize, unit_scale = _iym_common_transform(params, frame, kind)
    smooth = _iym_bool(_iym_get(params, "SmoothShading", True, frame), True)
    base_color = _iym_color(_iym_get(params, "BaseColor", "#FFFFFFFF", frame), "#ffffffff")
    emissive_color = _iym_color(_iym_get(params, "EmissiveColor", "#FFFFFFFF", frame), "#ffffffff")
    metallic = _iym_clamp(_iym_float(_iym_get(params, "Metallic", 0.0, frame), 0.0), 0.0, 1.0)
    roughness = _iym_clamp(_iym_float(_iym_get(params, "Roughness", 0.5, frame), 0.5), 0.04, 1.0)
    transmission = _iym_clamp(_iym_float(_iym_get(params, "Transmission", 0.0, frame), 0.0), 0.0, 1.0)
    ior = _iym_clamp(_iym_float(_iym_get(params, "Ior", 1.45, frame), 1.45), 1.0, 2.5)
    emissive_intensity = max(0.0, _iym_float(_iym_get(params, "EmissiveIntensity", 0.0, frame), 0.0))
    cull = _iym_bool(_iym_get(params, "CullBackface", False, frame), False)
    parts = _iym_parse_parts(_iym_get(params, "PartVisibilityData", "", frame))
    mods = _iym_parse_modifiers(_iym_get(params, "ModifierStackData", "", frame))
    texture = _iym_texture(shape, params, root_path)

    if kind == "bezier":
        primitive_params = {
            "interpolation": _iym_interp(_iym_get(params, "BezierInterpolation", 0, frame)),
            "line_style": _iym_line_style(_iym_get(params, "BezierLineStyle", 0, frame)),
            "sides": _iym_int(_iym_get(params, "BezierSides", 12, frame), 12, 3, 64),
            "resolution": _iym_int(_iym_get(params, "BezierResolution", 16, frame), 16, 2, 64),
            "closed": _iym_bool(_iym_get(params, "BezierClosed", False, frame), False),
            "start_cap": _iym_cap(_iym_get(params, "BezierStartCap", 0, frame)),
            "end_cap": _iym_cap(_iym_get(params, "BezierEndCap", 0, frame)),
            "points": _iym_bezier_points(_iym_get(params, "BezierCurveData", "", frame)),
            "smooth": smooth,
        }
    elif kind == "noise3d":
        def noise(key, default):
            return _iym_float(_iym_get(params, key, default, frame), default)

        primitive_params = {
            "noise_type": int(round(noise("NoiseType", 0))),
            "render_mode": int(round(noise("NoiseRenderMode", 0))),
            "scale": [max(0.01, noise("NoiseScaleX", 3.0)), max(0.01, noise("NoiseScaleY", 3.0)), max(0.01, noise("NoiseScaleZ", 3.0))],
            "complexity": _iym_clamp(noise("NoiseComplexity", 4.0), 1.0, 8.0),
            "threshold": _iym_clamp(noise("NoiseThreshold", 0.42), 0.0, 1.0),
            "softness": _iym_clamp(noise("NoiseSoftness", 0.25), 0.002, 1.0),
            "density": _iym_clamp(noise("NoiseDensity", 2.0), 0.01, 30.0),
            "bump_strength": noise("NoiseBumpStrength", 0.45),
            "step_count": _iym_int(noise("NoiseStepCount", 48.0), 48, 16, 128),
            "offset": [noise("NoiseOffsetX", 0.0), noise("NoiseOffsetY", 0.0), noise("NoiseOffsetZ", 0.0)],
            "evolution": noise("NoiseEvolution", 0.0),
            "seed": noise("NoiseSeed", 1.0),
            "invert": _iym_bool(_iym_get(params, "NoiseInvert", False, frame), False),
            "color_a": _iym_color(_iym_get(params, "NoiseColorA", "#FFC8C8C8", frame), "#ffc8c8c8"),
            "color_a_alpha": _iym_clamp(noise("NoiseColorAAlpha", 100.0) / 100.0, 0.0, 1.0),
            "color_b": _iym_color(_iym_get(params, "NoiseColorB", "#FFFFFFFF", frame), "#ffffffff"),
            "color_b_alpha": _iym_clamp(noise("NoiseColorBAlpha", 100.0) / 100.0, 0.0, 1.0),
            "emission_strength": max(0.0, noise("NoiseEmissionStrength", 0.0)),
        }
    else:
        primitive_params = {
            "segments": _iym_int(_iym_get(params, "Segments", 24, frame), 24, 3, 64),
            "rings": _iym_int(_iym_get(params, "Rings", 16, frame), 16, 3, 48),
            "subdivisions": _iym_int(_iym_get(params, "Subdivisions", 2, frame), 2, 0, 4),
            "tube_radius": _iym_clamp(_iym_float(_iym_get(params, "TubeRadius", 0.35, frame), 0.35), 0.05, 0.90),
            "smooth": smooth,
        }

    item = {
        "type": "primitive",
        "name": _iym_name(shape, kind),
        "primitive": kind,
        "primitive_params": primitive_params,
        "location": [0.0, 0.0, 0.0],
        "rotation": rot,
        "scale": [base * master * sx, base * master * sy, base * master * sz],
        "color": base_color,
        "roughness": roughness,
        "metallic": metallic,
        "emissive": emissive_color,
        "emissive_intensity": emissive_intensity,
        "transmission": transmission,
        "ior": ior,
        "cull_backface": cull,
        "ground_to_origin": ground,
    }
    if texture:
        item["texture"] = texture
    if parts:
        item["part_visibility"] = parts
    if mods:
        item["modifiers"] = mods
    return item


def iy_model(shape, frame, root):
    """Convert an Iyahon D3DModelShapeParameter / D3DPrimitiveShapeParameter to an item dict."""
    root_path = Path(root).resolve() if root is not None else Path.cwd()
    params = _iym_params(shape)
    if _iym_detect(shape, params, frame) == "model":
        return _iym_model_item(shape, params, frame, root_path)
    return _iym_primitive_item(shape, params, frame, root_path)
