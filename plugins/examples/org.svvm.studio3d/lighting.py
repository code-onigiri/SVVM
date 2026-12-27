"""SVVM Studio 3D lighting: camera, lights, world, fog, environment and render settings."""

import math
from pathlib import Path

_S3D_LIGHT_MARK = "svvm_studio_lighting"
_S3D_LIGHT_TOP_KEYS = frozenset(("camera", "lights", "world", "fog", "environment", "render"))
_S3D_LIGHT_CAMERA_KEYS = frozenset((
    "name", "location", "rotation", "target", "lens", "sensor_width",
    "sensor_height", "clip_start", "clip_end", "dof", "path",
))
_S3D_LIGHT_DOF_KEYS = frozenset((
    "enabled", "fstop", "focus_distance", "focus_object", "blades", "ratio",
    "rotation",
))
_S3D_LIGHT_PATH_KEYS = frozenset((
    "frame", "location", "rotation", "target", "lens", "focus_distance",
))
_S3D_LIGHT_COMMON_KEYS = frozenset((
    "name", "type", "location", "rotation", "target", "energy", "color", "shadow",
))
_S3D_LIGHT_TYPE_KEYS = {
    "point": frozenset(("radius", "range")),
    "sun": frozenset(("angle",)),
    "spot": frozenset(("radius", "spot_size", "spot_blend", "range")),
    "area": frozenset(("shape", "size", "size_y", "spread", "range")),
}
_S3D_LIGHT_AREA_SHAPES = ("SQUARE", "RECTANGLE", "DISK", "ELLIPSE")
_S3D_LIGHT_WORLD_KEYS = frozenset(("hdri", "color", "strength", "rotation", "background"))
_S3D_LIGHT_FOG_KEYS = frozenset(("enabled", "density", "color", "anisotropy", "size"))
_S3D_LIGHT_ENV_KEYS = frozenset((
    "volumetric_start", "volumetric_end", "volumetric_samples",
    "volumetric_tile_size", "volumetric_shadows", "ambient_occlusion",
    "ambient_occlusion_distance",
))
_S3D_LIGHT_RENDER_KEYS = frozenset((
    "engine", "exposure", "samples", "antialias", "denoise",
    "max_bounces", "diffuse_bounces", "glossy_bounces", "transmission_bounces",
    "transparent_bounces", "clamp_indirect", "filter_glossy", "noise_threshold",
    "transparent_glass", "motion_blur", "motion_blur_shutter",
))
_S3D_LIGHT_ENGINES = ("eevee", "cycles", "workbench")
_S3D_LIGHT_AA = ("OFF", "FXAA", "5", "8", "11", "16", "32")
_S3D_LIGHT_TILE_SIZES = ("1", "2", "4", "8", "16")
_S3D_LIGHT_DEFAULT_LIGHTS = (
    {
        "name": "StudioLight_Key", "type": "area",
        "location": (4.0, -4.0, 6.0), "target": (0.0, 0.0, 0.0),
        "energy": 1000.0, "shape": "DISK", "size": 4.0,
    },
    {
        "name": "StudioLight_Fill", "type": "area",
        "location": (-5.0, -2.0, 3.0), "target": (0.0, 0.0, 0.0),
        "energy": 300.0, "shape": "DISK", "size": 5.0,
    },
    {
        "name": "StudioLight_Rim", "type": "area",
        "location": (0.0, 5.0, 5.0), "target": (0.0, 0.0, 0.0),
        "energy": 800.0, "shape": "DISK", "size": 3.0,
    },
)


def _s3d_light_check_keys(obj, allowed, field):
    unknown = set(obj) - allowed
    if unknown:
        raise ValueError(f"{field} has unknown keys: {sorted(unknown)}")


def _s3d_light_number(value, field):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{field} must be a number")
    value = float(value)
    if not math.isfinite(value):
        raise ValueError(f"{field} must be finite")
    return value


def _s3d_light_int(value, field, minimum=None, maximum=None):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{field} must be an integer")
    value = float(value)
    if not math.isfinite(value) or not value.is_integer():
        raise ValueError(f"{field} must be an integer")
    value = int(value)
    if minimum is not None and value < minimum:
        raise ValueError(f"{field} must be >= {minimum}")
    if maximum is not None and value > maximum:
        raise ValueError(f"{field} must be <= {maximum}")
    return value


def _s3d_light_bool(value, field):
    if not isinstance(value, bool):
        raise ValueError(f"{field} must be true/false")
    return value


def _s3d_light_vec(value, n, field, scalar=False):
    if scalar and isinstance(value, (int, float)) and not isinstance(value, bool):
        return (_s3d_light_number(value, field),) * n
    if not isinstance(value, (list, tuple)) or len(value) != n:
        raise ValueError(f"{field} must be a list of {n} numbers")
    return tuple(_s3d_light_number(v, field) for v in value)


def _s3d_light_color(value, field):
    if isinstance(value, str):
        h = value.strip().lstrip("#")
        if len(h) == 3:
            h = "".join(c * 2 for c in h)
        if len(h) == 8:
            h = h[:6]
        if len(h) != 6:
            raise ValueError(f"{field} hex must be #rgb or #rrggbb")
        try:
            raw = [int(h[i:i + 2], 16) / 255.0 for i in (0, 2, 4)]
        except ValueError:
            raise ValueError(f"{field} has invalid hex color: {value!r}") from None
        return tuple(
            c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
            for c in raw
        )
    if isinstance(value, (list, tuple)) and len(value) == 3:
        vals = [_s3d_light_number(c, field) for c in value]
        if any(c < 0.0 or c > 1.0 for c in vals):
            raise ValueError(f"{field} components must be in 0..1")
        return tuple(vals)
    raise ValueError(f"{field} must be a hex string or [r, g, b] in 0..1")


def _s3d_light_file_path(value, field):
    if not isinstance(value, str) or not value:
        raise ValueError(f"{field} must be a non-empty path string")
    p = Path(value).expanduser()
    if not p.is_absolute():
        p = Path.cwd() / p
    p = p.resolve()
    if not p.is_file():
        raise ValueError(f"{field} not found: {p}")
    return p


def _s3d_light_distance(a, b):
    return math.sqrt(sum((a[i] - b[i]) ** 2 for i in range(3)))


def _s3d_light_aim(location, target, field):
    dx = target[0] - location[0]
    dy = target[1] - location[1]
    dz = target[2] - location[2]
    if dx * dx + dy * dy + dz * dz < 1e-18:
        raise ValueError(f"{field} target must differ from location")
    from mathutils import Vector

    direction = Vector((dx, dy, dz))
    return tuple(direction.to_track_quat('-Z', 'Y').to_euler())


def _s3d_light_parse_dof(spec, field):
    if "dof" not in spec:
        return None
    raw = spec["dof"]
    if not isinstance(raw, dict):
        raise ValueError(f"{field}.dof must be an object")
    _s3d_light_check_keys(raw, _S3D_LIGHT_DOF_KEYS, f"{field}.dof")
    dof = {
        "enabled": _s3d_light_bool(raw.get("enabled", True), f"{field}.dof.enabled"),
        "fstop": _s3d_light_number(raw.get("fstop", 2.8), f"{field}.dof.fstop"),
        "focus_distance": None,
        "focus_object": None,
        "blades": _s3d_light_int(raw.get("blades", 0), f"{field}.dof.blades", 0, 16),
        "ratio": _s3d_light_number(raw.get("ratio", 1.0), f"{field}.dof.ratio"),
        "rotation": math.radians(
            _s3d_light_number(raw.get("rotation", 0.0), f"{field}.dof.rotation")
        ),
    }
    if dof["fstop"] <= 0.0:
        raise ValueError(f"{field}.dof.fstop must be > 0")
    if dof["ratio"] < 0.01:
        raise ValueError(f"{field}.dof.ratio must be >= 0.01")
    if "focus_distance" in raw:
        dof["focus_distance"] = _s3d_light_number(raw["focus_distance"], f"{field}.dof.focus_distance")
        if dof["focus_distance"] <= 0.0:
            raise ValueError(f"{field}.dof.focus_distance must be > 0")
    if "focus_object" in raw:
        name = raw["focus_object"]
        if not isinstance(name, str) or not name:
            raise ValueError(f"{field}.dof.focus_object must be a non-empty string")
        dof["focus_object"] = name
    return dof


def _s3d_light_parse_camera(spec, scene):
    raw = spec.get("camera", {})
    if not isinstance(raw, dict):
        raise ValueError("spec['camera'] must be an object")
    _s3d_light_check_keys(raw, _S3D_LIGHT_CAMERA_KEYS, "camera")
    cam = {
        "name": raw.get("name", "StudioLight_Camera"),
        "name_set": "name" in raw,
        "location": _s3d_light_vec(raw.get("location", (0.0, 0.0, 10.0)), 3, "camera.location"),
        "rotation": None,
        "target": (0.0, 0.0, 0.0),
        "lens": _s3d_light_number(raw.get("lens", 50.0), "camera.lens"),
        "sensor_width": _s3d_light_number(raw.get("sensor_width", 36.0), "camera.sensor_width"),
        "sensor_height": _s3d_light_number(raw.get("sensor_height", 24.0), "camera.sensor_height"),
        "clip_start": _s3d_light_number(raw.get("clip_start", 0.1), "camera.clip_start"),
        "clip_end": _s3d_light_number(raw.get("clip_end", 1000.0), "camera.clip_end"),
        "dof": _s3d_light_parse_dof(raw, "camera"),
        "path": [],
    }
    if not isinstance(cam["name"], str) or not cam["name"]:
        raise ValueError("camera.name must be a non-empty string")
    if cam["lens"] <= 0.0:
        raise ValueError("camera.lens must be > 0")
    if cam["sensor_width"] <= 0.0 or cam["sensor_height"] <= 0.0:
        raise ValueError("camera sensor_width and sensor_height must be > 0")
    if cam["clip_start"] <= 0.0 or cam["clip_end"] <= cam["clip_start"]:
        raise ValueError("camera clip_start must be > 0 and clip_end must be > clip_start")
    has_rot = "rotation" in raw
    has_target = "target" in raw
    if has_rot and has_target:
        raise ValueError("camera cannot set both rotation and target")
    if has_target:
        cam["target"] = _s3d_light_vec(raw["target"], 3, "camera.target")
    if has_rot:
        cam["rotation"] = tuple(
            math.radians(a) for a in _s3d_light_vec(raw["rotation"], 3, "camera.rotation")
        )
    if not has_rot:
        _s3d_light_aim(cam["location"], cam["target"], "camera")

    if cam["dof"] is not None and cam["dof"]["focus_object"] is not None:
        obj = scene.objects.get(cam["dof"]["focus_object"])
        if obj is None:
            raise ValueError(f"camera.dof.focus_object not found: {cam['dof']['focus_object']!r}")
        cam["dof"]["focus_object"] = obj

    if "path" in raw:
        path = raw["path"]
        if not isinstance(path, list):
            raise ValueError("camera.path must be a list")
        if len(path) < 2:
            raise ValueError("camera.path needs at least 2 keyframes")
        for i, kf in enumerate(path):
            f = f"camera.path[{i}]"
            if not isinstance(kf, dict):
                raise ValueError(f"{f} must be an object")
            _s3d_light_check_keys(kf, _S3D_LIGHT_PATH_KEYS, f)
            if "frame" not in kf:
                raise ValueError(f"{f}.frame is required")
            if "location" not in kf:
                raise ValueError(f"{f}.location is required")
            if "rotation" in kf and "target" in kf:
                raise ValueError(f"{f} cannot set both rotation and target")
            item = {
                "frame": _s3d_light_number(kf["frame"], f"{f}.frame"),
                "location": _s3d_light_vec(kf["location"], 3, f"{f}.location"),
                "rotation": None,
                "target": None,
                "lens": None,
                "focus_distance": None,
            }
            if "rotation" in kf:
                item["rotation"] = tuple(
                    math.radians(a) for a in _s3d_light_vec(kf["rotation"], 3, f"{f}.rotation")
                )
            else:
                item["target"] = (
                    _s3d_light_vec(kf["target"], 3, f"{f}.target")
                    if "target" in kf else cam["target"]
                )
                _s3d_light_aim(item["location"], item["target"], f)
            if "lens" in kf:
                item["lens"] = _s3d_light_number(kf["lens"], f"{f}.lens")
                if item["lens"] <= 0.0:
                    raise ValueError(f"{f}.lens must be > 0")
            if "focus_distance" in kf:
                item["focus_distance"] = _s3d_light_number(
                    kf["focus_distance"], f"{f}.focus_distance"
                )
                if item["focus_distance"] <= 0.0:
                    raise ValueError(f"{f}.focus_distance must be > 0")
            cam["path"].append(item)
        cam["path"].sort(key=lambda k: k["frame"])
        for a, b in zip(cam["path"], cam["path"][1:]):
            if a["frame"] == b["frame"]:
                raise ValueError("camera.path frame values must be unique")
    return cam


def _s3d_light_parse_light(item, idx):
    field = f"lights[{idx}]"
    if not isinstance(item, dict):
        raise ValueError(f"{field} must be an object")
    kind = item.get("type")
    if not isinstance(kind, str):
        raise ValueError(f"{field}.type must be a string")
    kind = kind.lower()
    if kind not in _S3D_LIGHT_TYPE_KEYS:
        raise ValueError(f"{field}.type must be one of {tuple(_S3D_LIGHT_TYPE_KEYS)}")
    _s3d_light_check_keys(item, _S3D_LIGHT_COMMON_KEYS | _S3D_LIGHT_TYPE_KEYS[kind], field)
    name = item.get("name", f"StudioLight_{idx + 1}")
    if not isinstance(name, str) or not name:
        raise ValueError(f"{field}.name must be a non-empty string")
    light = {
        "name": name,
        "type": kind,
        "location": _s3d_light_vec(item.get("location", (0.0, 0.0, 5.0)), 3, f"{field}.location"),
        "rotation": None,
        "target": None,
        "energy": _s3d_light_number(
            item.get("energy", 3.0 if kind == "sun" else 1000.0), f"{field}.energy"
        ),
        "color": _s3d_light_color(item.get("color", (1.0, 1.0, 1.0)), f"{field}.color"),
        "shadow": _s3d_light_bool(item.get("shadow", True), f"{field}.shadow"),
    }
    if light["energy"] < 0.0:
        raise ValueError(f"{field}.energy must be >= 0")
    has_rot = "rotation" in item
    has_target = "target" in item
    if has_rot and has_target:
        raise ValueError(f"{field} cannot set both rotation and target")
    if has_rot:
        light["rotation"] = tuple(
            math.radians(a) for a in _s3d_light_vec(item["rotation"], 3, f"{field}.rotation")
        )
    elif kind != "point":
        light["target"] = (
            _s3d_light_vec(item["target"], 3, f"{field}.target") if has_target else (0.0, 0.0, 0.0)
        )
        _s3d_light_aim(light["location"], light["target"], field)

    if kind == "point":
        light["radius"] = _s3d_light_number(item.get("radius", 0.25), f"{field}.radius")
        if light["radius"] < 0.0:
            raise ValueError(f"{field}.radius must be >= 0")
    elif kind == "sun":
        light["angle"] = _s3d_light_number(item.get("angle", 0.526), f"{field}.angle")
        if light["angle"] < 0.0 or light["angle"] > 180.0:
            raise ValueError(f"{field}.angle must be in 0..180 degrees")
    elif kind == "spot":
        light["radius"] = _s3d_light_number(item.get("radius", 0.25), f"{field}.radius")
        light["spot_size"] = _s3d_light_number(item.get("spot_size", 45.0), f"{field}.spot_size")
        light["spot_blend"] = _s3d_light_number(item.get("spot_blend", 0.15), f"{field}.spot_blend")
        if light["radius"] < 0.0:
            raise ValueError(f"{field}.radius must be >= 0")
        if light["spot_size"] <= 0.0 or light["spot_size"] > 180.0:
            raise ValueError(f"{field}.spot_size must be in (0, 180] degrees")
        if light["spot_blend"] < 0.0 or light["spot_blend"] > 1.0:
            raise ValueError(f"{field}.spot_blend must be in 0..1")
    else:
        shape = item.get("shape", "SQUARE")
        if not isinstance(shape, str):
            raise ValueError(f"{field}.shape must be a string")
        shape = shape.upper()
        if shape not in _S3D_LIGHT_AREA_SHAPES:
            raise ValueError(f"{field}.shape must be one of {_S3D_LIGHT_AREA_SHAPES}")
        light["shape"] = shape
        light["size"] = _s3d_light_number(item.get("size", 1.0), f"{field}.size")
        light["size_y"] = _s3d_light_number(item.get("size_y", 1.0), f"{field}.size_y")
        if light["size"] <= 0.0 or light["size_y"] <= 0.0:
            raise ValueError(f"{field}.size and size_y must be > 0")
        if "spread" in item:
            light["spread"] = _s3d_light_number(item["spread"], f"{field}.spread")
            if light["spread"] < 0.0 or light["spread"] > 180.0:
                raise ValueError(f"{field}.spread must be in 0..180 degrees")
    if kind != "sun":
        light["range"] = _s3d_light_number(item.get("range", 0.0), f"{field}.range")
        if light["range"] < 0.0:
            raise ValueError(f"{field}.range must be >= 0")
    return light


def _s3d_light_parse_lights(spec):
    if "lights" not in spec:
        return [_s3d_light_parse_light(dict(light), i) for i, light in enumerate(_S3D_LIGHT_DEFAULT_LIGHTS)]
    raw = spec["lights"]
    if not isinstance(raw, list):
        raise ValueError("spec['lights'] must be a list")
    return [_s3d_light_parse_light(item, i) for i, item in enumerate(raw)]


def _s3d_light_parse_world(spec):
    if "world" not in spec:
        return {
            "hdri": None, "color": (0.05, 0.05, 0.05),
            "strength": 1.0, "rotation": 0.0, "background": False,
        }
    raw = spec["world"]
    if not isinstance(raw, dict):
        raise ValueError("spec['world'] must be an object")
    _s3d_light_check_keys(raw, _S3D_LIGHT_WORLD_KEYS, "world")
    if "hdri" in raw and "color" in raw:
        raise ValueError("world cannot set both hdri and color")
    hdri = _s3d_light_file_path(raw["hdri"], "world.hdri") if "hdri" in raw else None
    color = _s3d_light_color(raw["color"], "world.color") if "color" in raw else (0.05, 0.05, 0.05)
    strength = _s3d_light_number(raw.get("strength", 1.0), "world.strength")
    if strength < 0.0:
        raise ValueError("world.strength must be >= 0")
    return {
        "hdri": hdri,
        "color": color,
        "strength": strength,
        "rotation": _s3d_light_number(raw.get("rotation", 0.0), "world.rotation"),
        "background": _s3d_light_bool(
            raw.get("background", hdri is not None or "color" in raw), "world.background"
        ),
    }


def _s3d_light_parse_fog(spec):
    if "fog" not in spec:
        return {
            "enabled": False, "density": 0.01, "color": (1.0, 1.0, 1.0),
            "anisotropy": 0.0, "size": 200.0,
        }
    raw = spec["fog"]
    if not isinstance(raw, dict):
        raise ValueError("spec['fog'] must be an object")
    _s3d_light_check_keys(raw, _S3D_LIGHT_FOG_KEYS, "fog")
    fog = {
        "enabled": _s3d_light_bool(raw.get("enabled", True), "fog.enabled"),
        "density": _s3d_light_number(raw.get("density", 0.01), "fog.density"),
        "color": _s3d_light_color(raw.get("color", (1.0, 1.0, 1.0)), "fog.color"),
        "anisotropy": _s3d_light_number(raw.get("anisotropy", 0.0), "fog.anisotropy"),
        "size": _s3d_light_number(raw.get("size", 200.0), "fog.size"),
    }
    if fog["density"] < 0.0:
        raise ValueError("fog.density must be >= 0")
    if fog["anisotropy"] < -1.0 or fog["anisotropy"] > 1.0:
        raise ValueError("fog.anisotropy must be in -1..1")
    if fog["size"] <= 0.0:
        raise ValueError("fog.size must be > 0")
    return fog


def _s3d_light_parse_environment(spec):
    if "environment" not in spec:
        return {}
    raw = spec["environment"]
    if not isinstance(raw, dict):
        raise ValueError("spec['environment'] must be an object")
    _s3d_light_check_keys(raw, _S3D_LIGHT_ENV_KEYS, "environment")
    env = {}
    if "volumetric_start" in raw:
        env["volumetric_start"] = _s3d_light_number(raw["volumetric_start"], "environment.volumetric_start")
        if env["volumetric_start"] < 0.0:
            raise ValueError("environment.volumetric_start must be >= 0")
    if "volumetric_end" in raw:
        env["volumetric_end"] = _s3d_light_number(raw["volumetric_end"], "environment.volumetric_end")
        if env["volumetric_end"] <= 0.0:
            raise ValueError("environment.volumetric_end must be > 0")
    if "volumetric_start" in env and "volumetric_end" in env and env["volumetric_end"] <= env["volumetric_start"]:
        raise ValueError("environment.volumetric_end must be > volumetric_start")
    if "volumetric_samples" in raw:
        env["volumetric_samples"] = _s3d_light_int(
            raw["volumetric_samples"], "environment.volumetric_samples", 1, 1024
        )
    if "volumetric_tile_size" in raw:
        tile = raw["volumetric_tile_size"]
        if isinstance(tile, (int, float)) and not isinstance(tile, bool) and float(tile).is_integer():
            tile = str(int(tile))
        if not isinstance(tile, str) or tile not in _S3D_LIGHT_TILE_SIZES:
            raise ValueError(f"environment.volumetric_tile_size must be one of {_S3D_LIGHT_TILE_SIZES}")
        env["volumetric_tile_size"] = tile
    if "volumetric_shadows" in raw:
        env["volumetric_shadows"] = _s3d_light_bool(
            raw["volumetric_shadows"], "environment.volumetric_shadows"
        )
    if "ambient_occlusion" in raw:
        env["ambient_occlusion"] = _s3d_light_bool(
            raw["ambient_occlusion"], "environment.ambient_occlusion"
        )
    if "ambient_occlusion_distance" in raw:
        env["ambient_occlusion_distance"] = _s3d_light_number(
            raw["ambient_occlusion_distance"], "environment.ambient_occlusion_distance"
        )
        if env["ambient_occlusion_distance"] < 0.0:
            raise ValueError("environment.ambient_occlusion_distance must be >= 0")
    return env


def _s3d_light_parse_antialias(value):
    if isinstance(value, bool):
        value = "8" if value else "OFF"
    elif isinstance(value, (int, float)) and not isinstance(value, bool):
        value = str(_s3d_light_int(value, "render.antialias"))
    if not isinstance(value, str):
        raise ValueError("render.antialias must be a string, integer or boolean")
    value = value.strip().upper()
    if value not in _S3D_LIGHT_AA:
        raise ValueError(f"render.antialias must be one of {_S3D_LIGHT_AA}")
    return value


def _s3d_light_parse_render(spec):
    if "render" not in spec:
        raw = {}
    else:
        raw = spec["render"]
        if not isinstance(raw, dict):
            raise ValueError("spec['render'] must be an object")
        _s3d_light_check_keys(raw, _S3D_LIGHT_RENDER_KEYS, "render")
    engine = raw.get("engine", "eevee")
    if not isinstance(engine, str):
        raise ValueError("render.engine must be a string")
    engine = engine.lower()
    if engine not in _S3D_LIGHT_ENGINES:
        raise ValueError(f"render.engine must be one of {_S3D_LIGHT_ENGINES}")
    render = {
        "engine": engine,
        "exposure": _s3d_light_number(raw.get("exposure", 0.0), "render.exposure"),
        "samples": _s3d_light_int(raw.get("samples", 64), "render.samples", 1, 4096),
        "antialias": _s3d_light_parse_antialias(raw.get("antialias", "8")),
        "denoise": _s3d_light_bool(raw.get("denoise", False), "render.denoise"),
    }
    if render["denoise"] and engine != "cycles":
        raise ValueError("render.denoise is only supported with engine 'cycles'")
    for key, lo, hi in (
        ("max_bounces", 1, 64),
        ("diffuse_bounces", 0, 64),
        ("glossy_bounces", 0, 64),
        ("transmission_bounces", 0, 64),
        ("transparent_bounces", 0, 128),
    ):
        if key in raw:
            render[key] = _s3d_light_int(raw[key], f"render.{key}", lo, hi)
    for key, lo, hi in (
        ("clamp_indirect", 0.0, 100.0),
        ("filter_glossy", 0.0, 10.0),
        ("noise_threshold", 0.0, 1.0),
        ("motion_blur_shutter", 0.0, 1.0),
    ):
        if key in raw:
            render[key] = _s3d_light_number(raw[key], f"render.{key}")
            if render[key] < lo or render[key] > hi:
                raise ValueError(f"render.{key} must be in {lo}..{hi}")
    for key in ("transparent_glass", "motion_blur"):
        if key in raw:
            render[key] = _s3d_light_bool(raw[key], f"render.{key}")
    return render


def _s3d_light_remove_owned(bpy, scene):
    for obj in list(scene.objects):
        if not obj.get(_S3D_LIGHT_MARK):
            continue
        data = obj.data
        mats = list(data.materials) if data is not None and hasattr(data, "materials") else []
        bpy.data.objects.remove(obj, do_unlink=True)
        if data is not None and data.users == 0:
            if isinstance(data, bpy.types.Light):
                bpy.data.lights.remove(data)
            elif isinstance(data, bpy.types.Mesh):
                bpy.data.meshes.remove(data)
        for mat in mats:
            if mat.get(_S3D_LIGHT_MARK) and mat.users == 0:
                bpy.data.materials.remove(mat)


def _s3d_light_apply_camera(bpy, scene, cam_spec):
    cam = scene.camera
    if cam is None or cam.type != 'CAMERA':
        cam_data = bpy.data.cameras.new(cam_spec["name"])
        cam = bpy.data.objects.new(cam_spec["name"], cam_data)
        scene.collection.objects.link(cam)
        scene.camera = cam
    elif cam_spec["name_set"]:
        cam.name = cam_spec["name"]
    cam.animation_data_clear()
    cam.data.animation_data_clear()
    cam.rotation_mode = 'XYZ'
    base_rotation = (
        cam_spec["rotation"]
        if cam_spec["rotation"] is not None
        else _s3d_light_aim(cam_spec["location"], cam_spec["target"], "camera")
    )
    cam.location = cam_spec["location"]
    cam.rotation_euler = base_rotation
    data = cam.data
    data.lens = cam_spec["lens"]
    data.sensor_width = cam_spec["sensor_width"]
    data.sensor_height = cam_spec["sensor_height"]
    data.clip_start = cam_spec["clip_start"]
    data.clip_end = cam_spec["clip_end"]

    dof = cam_spec["dof"]
    cam_dof = data.dof
    if dof is None:
        cam_dof.use_dof = False
        cam_dof.focus_object = None
    else:
        cam_dof.use_dof = dof["enabled"]
        cam_dof.aperture_fstop = dof["fstop"]
        cam_dof.aperture_blades = dof["blades"]
        cam_dof.aperture_ratio = dof["ratio"]
        cam_dof.aperture_rotation = dof["rotation"]
        cam_dof.focus_object = dof["focus_object"]
        focus_distance = dof["focus_distance"]
        if focus_distance is None:
            focus_distance = _s3d_light_distance(cam_spec["location"], cam_spec["target"])
            if focus_distance < 1e-6:
                focus_distance = 10.0
        cam_dof.focus_distance = focus_distance

    path = cam_spec["path"]
    if not path:
        return
    base_lens = cam_spec["lens"]
    base_focus = cam_dof.focus_distance
    any_lens = any(kf["lens"] is not None for kf in path)
    any_focus = bool(
        dof is not None and dof["enabled"] and dof["focus_object"] is None
        and any(kf["focus_distance"] is not None for kf in path)
    )
    for kf in path:
        cam.location = kf["location"]
        cam.rotation_euler = (
            kf["rotation"]
            if kf["rotation"] is not None
            else _s3d_light_aim(kf["location"], kf["target"], "camera.path")
        )
        cam.keyframe_insert(data_path="location", frame=kf["frame"])
        cam.keyframe_insert(data_path="rotation_euler", frame=kf["frame"])
        if any_lens:
            data.lens = kf["lens"] if kf["lens"] is not None else base_lens
            data.keyframe_insert(data_path="lens", frame=kf["frame"])
        if any_focus:
            cam_dof.focus_distance = kf["focus_distance"] if kf["focus_distance"] is not None else base_focus
            data.keyframe_insert(data_path="dof.focus_distance", frame=kf["frame"])
    cam.location = cam_spec["location"]
    cam.rotation_euler = base_rotation
    data.lens = base_lens
    cam_dof.focus_distance = base_focus


def _s3d_light_apply_lights(bpy, scene, lights):
    for light in lights:
        kind = light["type"]
        data = bpy.data.lights.new(light["name"], type=kind.upper())
        data.energy = light["energy"]
        data.color = light["color"]
        data.use_shadow = light["shadow"]
        if light.get("range", 0.0) > 0.0:
            data.use_custom_distance = True
            data.cutoff_distance = light["range"]
        if kind == "point":
            data.shadow_soft_size = light["radius"]
        elif kind == "sun":
            data.angle = math.radians(light["angle"])
        elif kind == "spot":
            data.shadow_soft_size = light["radius"]
            data.spot_size = math.radians(light["spot_size"])
            data.spot_blend = light["spot_blend"]
        else:
            data.shape = light["shape"]
            data.size = light["size"]
            data.size_y = light["size_y"]
            if light.get("spread") is not None:
                data.spread = math.radians(light["spread"])
        obj = bpy.data.objects.new(light["name"], data)
        obj[_S3D_LIGHT_MARK] = True
        scene.collection.objects.link(obj)
        obj.rotation_mode = 'XYZ'
        obj.location = light["location"]
        if light["rotation"] is not None:
            obj.rotation_euler = light["rotation"]
        elif light["target"] is not None:
            obj.rotation_euler = _s3d_light_aim(light["location"], light["target"], "light")


def _s3d_light_apply_world(bpy, scene, world_spec):
    world = scene.world
    if world is None:
        world = bpy.data.worlds.new("StudioLight_World")
        scene.world = world
    world.use_nodes = True
    tree = world.node_tree
    tree.nodes.clear()
    out = tree.nodes.new("ShaderNodeOutputWorld")
    bg = tree.nodes.new("ShaderNodeBackground")
    bg.inputs["Color"].default_value = (*world_spec["color"], 1.0)
    bg.inputs["Strength"].default_value = world_spec["strength"]
    if world_spec["hdri"] is not None:
        try:
            image = bpy.data.images.load(str(world_spec["hdri"]), check_existing=True)
        except (RuntimeError, OSError) as exc:
            raise ValueError(f"world.hdri failed to load: {exc}") from None
        tex = tree.nodes.new("ShaderNodeTexEnvironment")
        tex.image = image
        coord = tree.nodes.new("ShaderNodeTexCoord")
        mapping = tree.nodes.new("ShaderNodeMapping")
        mapping.inputs["Rotation"].default_value = (0.0, math.radians(world_spec["rotation"]), 0.0)
        tree.links.new(coord.outputs["Generated"], mapping.inputs["Vector"])
        tree.links.new(mapping.outputs["Vector"], tex.inputs["Vector"])
        tree.links.new(tex.outputs["Color"], bg.inputs["Color"])
    tree.links.new(bg.outputs["Background"], out.inputs["Surface"])


def _s3d_light_apply_fog(bpy, scene, fog):
    if not fog["enabled"] or fog["density"] <= 0.0:
        return
    import bmesh

    mesh = bpy.data.meshes.new("StudioLight_Fog")
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    bm.to_mesh(mesh)
    bm.free()
    mat = bpy.data.materials.new("StudioLight_Fog")
    mat[_S3D_LIGHT_MARK] = True
    mat.use_nodes = True
    tree = mat.node_tree
    tree.nodes.clear()
    out = tree.nodes.new("ShaderNodeOutputMaterial")
    scatter = tree.nodes.new("ShaderNodeVolumeScatter")
    scatter.inputs["Color"].default_value = (*fog["color"], 1.0)
    scatter.inputs["Density"].default_value = fog["density"]
    scatter.inputs["Anisotropy"].default_value = fog["anisotropy"]
    tree.links.new(scatter.outputs["Volume"], out.inputs["Volume"])
    mesh.materials.append(mat)
    obj = bpy.data.objects.new("StudioLight_Fog", mesh)
    obj[_S3D_LIGHT_MARK] = True
    scene.collection.objects.link(obj)
    obj.location = (0.0, 0.0, 0.0)
    obj.scale = (fog["size"], fog["size"], fog["size"])
    obj.hide_viewport = True
    obj.hide_render = False


def _s3d_light_apply_environment(scene, env, fog, engine):
    if engine != "eevee":
        return
    eevee = scene.eevee
    if "volumetric_start" in env:
        eevee.volumetric_start = env["volumetric_start"]
    if "volumetric_end" in env:
        eevee.volumetric_end = env["volumetric_end"]
    if "volumetric_samples" in env:
        eevee.volumetric_samples = env["volumetric_samples"]
    if "volumetric_tile_size" in env:
        eevee.volumetric_tile_size = env["volumetric_tile_size"]
    if "volumetric_shadows" in env:
        eevee.use_volumetric_shadows = env["volumetric_shadows"]
    if "ambient_occlusion" in env:
        eevee.use_raytracing = env["ambient_occlusion"]
        eevee.use_fast_gi = env["ambient_occlusion"]
        eevee.fast_gi_method = 'AMBIENT_OCCLUSION_ONLY'
    if "ambient_occlusion_distance" in env:
        eevee.fast_gi_distance = env["ambient_occlusion_distance"]
    if fog["enabled"] and fog["density"] > 0.0:
        if "volumetric_end" not in env:
            eevee.volumetric_end = max(float(eevee.volumetric_end), fog["size"])
        if "volumetric_shadows" not in env:
            eevee.use_volumetric_shadows = False


def _s3d_light_apply_render(bpy, scene, render, background):
    engine = render["engine"]
    try:
        ids = [item.identifier for item in scene.render.bl_rna.properties["engine"].enum_items]
    except (AttributeError, KeyError, TypeError):
        ids = []
    if engine == "eevee":
        candidates = []
        if not ids or "BLENDER_EEVEE_NEXT" in ids:
            candidates.append("BLENDER_EEVEE_NEXT")
        if not ids or "BLENDER_EEVEE" in ids:
            candidates.append("BLENDER_EEVEE")
        if not candidates:
            candidates = ["BLENDER_EEVEE_NEXT", "BLENDER_EEVEE"]
    elif engine == "cycles":
        candidates = ["CYCLES"]
    else:
        candidates = ["BLENDER_WORKBENCH"]
    last_error = None
    for engine_id in candidates:
        try:
            scene.render.engine = engine_id
            break
        except (TypeError, ValueError) as exc:
            last_error = exc
    else:
        raise ValueError(f"render engine unavailable: {engine}: {last_error}") from None
    scene.view_settings.exposure = render["exposure"]
    if engine == "eevee":
        scene.eevee.taa_render_samples = render["samples"]
    elif engine == "cycles":
        if not hasattr(scene, "cycles"):
            raise ValueError("Cycles render settings unavailable")
        scene.cycles.samples = render["samples"]
        scene.cycles.use_denoising = render["denoise"]
        for key, attr in (
            ("max_bounces", "max_bounces"),
            ("diffuse_bounces", "diffuse_bounces"),
            ("glossy_bounces", "glossy_bounces"),
            ("transmission_bounces", "transmission_bounces"),
            ("transparent_bounces", "transparent_max_bounces"),
            ("clamp_indirect", "sample_clamp_indirect"),
            ("filter_glossy", "blur_glossy"),
            ("noise_threshold", "adaptive_threshold"),
            ("transparent_glass", "film_transparent_glass"),
        ):
            if key in render and hasattr(scene.cycles, attr):
                setattr(scene.cycles, attr, render[key])
        if "noise_threshold" in render and hasattr(scene.cycles, "use_adaptive_sampling"):
            scene.cycles.use_adaptive_sampling = True
        if "motion_blur" in render:
            scene.render.use_motion_blur = render["motion_blur"]
        if "motion_blur_shutter" in render:
            scene.render.motion_blur_shutter = render["motion_blur_shutter"]
    else:
        scene.display.render_aa = render["antialias"]
        shading = scene.display.shading
        shading.use_scene_lights_render = True
        shading.use_scene_world_render = True
        shading.show_shadows = True
        shading.background_type = 'WORLD' if background else 'VIEWPORT'
    scene.render.film_transparent = not background


def studio_lighting(scene, spec):
    """Apply spec to a Blender scene; returns None."""
    import bpy

    if scene is None or not hasattr(scene, "collection") or not hasattr(scene, "render"):
        raise ValueError("scene must be a Blender scene")
    if not isinstance(spec, dict):
        raise ValueError("spec must be an object")
    _s3d_light_check_keys(spec, _S3D_LIGHT_TOP_KEYS, "spec")

    camera = _s3d_light_parse_camera(spec, scene)
    lights = _s3d_light_parse_lights(spec)
    world = _s3d_light_parse_world(spec)
    fog = _s3d_light_parse_fog(spec)
    environment = _s3d_light_parse_environment(spec)
    render = _s3d_light_parse_render(spec)

    _s3d_light_remove_owned(bpy, scene)
    _s3d_light_apply_render(bpy, scene, render, world["background"])
    _s3d_light_apply_camera(bpy, scene, camera)
    _s3d_light_apply_lights(bpy, scene, lights)
    _s3d_light_apply_world(bpy, scene, world)
    _s3d_light_apply_fog(bpy, scene, fog)
    _s3d_light_apply_environment(scene, environment, fog, render["engine"])
    return None
