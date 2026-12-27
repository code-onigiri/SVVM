"""Iyahon world/light/camera/atmosphere/DOF adapters for the studio scene spec.

The functions in this module only mutate the plain ``spec`` dictionary consumed
by ``studio_lighting``.  No ``bpy`` import is performed here.
"""

import math
from pathlib import Path


_IYW_DEFAULT_FOV = 56.7380926
_IYW_PERSPECTIVE_DISTANCE = 1000.0
_IYW_LIGHT_TYPES = ("sun", "point", "spot", "area")
_IYW_ENGINES = ("eevee", "cycles", "workbench")


def _iyw_num(value, default=0.0):
    if isinstance(value, bool) or value is None:
        return float(default)
    try:
        value = float(value)
    except (TypeError, ValueError):
        return float(default)
    return value if math.isfinite(value) else float(default)


def _iyw_int(value, default=0):
    return int(round(_iyw_num(value, default)))


def _iyw_bool(value, default=False):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return value != 0
    if isinstance(value, str):
        value = value.strip().lower()
        if value in ("true", "1", "yes", "on"):
            return True
        if value in ("false", "0", "no", "off", ""):
            return False
    return default


def _iyw_vec3(value, default=(0.0, 0.0, 0.0)):
    if isinstance(value, (list, tuple)) and len(value) >= 3:
        return tuple(_iyw_num(value[i], default[i]) for i in range(3))
    return tuple(default)


def _iyw_clamp(value, low, high):
    return low if value < low else high if value > high else value


def _iyw_type_text(shape, parent):
    parts = []
    for obj in (shape, parent):
        if not isinstance(obj, dict):
            continue
        for key in ("$type", "Type", "ShapeType2", "ShapeType", "EffectType", "type"):
            value = obj.get(key)
            if isinstance(value, str):
                parts.append(value.lower())
    return " ".join(parts)


def _iyw_kind(shape, parent):
    text = _iyw_type_text(shape, parent)
    if "d3dlight" in text or "lightshape" in text:
        return "light"
    if "d3denvironment" in text or "environmentshape" in text:
        return "environment"
    if "camerapath" in text:
        return "camera_path"
    if "atmosphere" in text:
        return "atmosphere"
    if "depthoffield" in text or "dof" in text:
        return "dof"
    if "Keyframes" in shape and any(k in shape for k in ("CurveType", "TimeControl", "LookAt")):
        return "camera_path"
    if "FocusDistance" in shape and "Aperture" in shape:
        return "dof"
    if "LightType" in shape or "DirectionX" in shape or "SpotOuterAngle" in shape:
        return "light"
    if any(k in shape for k in ("EnvironmentMapPath", "OverrideEnvironmentMap", "OverrideIblAndAmbient")):
        return "environment"
    if any(k in shape for k in ("EnableFog", "FogDensity", "EnableGodRays", "FogBackgroundBlend", "VolumetricIntensity")):
        return "atmosphere"
    return None


def _iyw_unwrap(shape):
    if isinstance(shape, dict):
        for key in ("ShapeParameter", "EffectParameter"):
            inner = shape.get(key)
            if isinstance(inner, dict):
                return inner, shape
    return shape, shape


def _iyw_enum(value, names, default):
    if isinstance(value, str):
        text = value.strip().lower()
        if text in names:
            return text
        for name in names:
            if name.startswith(text) and text:
                return name
        if text.lstrip("-").isdigit():
            value = int(text)
        else:
            return default
    index = _iyw_int(value, -1)
    return names[index] if 0 <= index < len(names) else default


def _iyw_light_kind(value):
    if isinstance(value, str):
        text = value.strip().lower()
        aliases = {
            "directional": "sun", "direction": "sun", "sunlight": "sun",
            "pointlight": "point", "spotlight": "spot", "arealight": "area",
        }
        if text in aliases:
            return aliases[text]
        if text in _IYW_LIGHT_TYPES:
            return text
        if text.isdigit():
            value = int(text)
        else:
            return "sun"
    index = _iyw_int(value, 0)
    return _IYW_LIGHT_TYPES[index] if 0 <= index < len(_IYW_LIGHT_TYPES) else "sun"


def _iyw_engine(value):
    if isinstance(value, str):
        text = value.strip().lower()
        for name in _IYW_ENGINES:
            if name in text:
                return name
        if text.isdigit():
            value = int(text)
        else:
            return "eevee"
    index = _iyw_int(value, 0)
    return _IYW_ENGINES[index] if 0 <= index < len(_IYW_ENGINES) else "eevee"


def _iyw_fog_mode(value):
    if isinstance(value, str):
        text = value.strip().lower()
        if text.startswith("vol"):
            return 1
        if text.startswith("lin"):
            return 2
        if text.startswith("exp"):
            return 0
        if text.isdigit():
            value = int(text)
        else:
            return 0
    return _iyw_int(value, 0)


def _iyw_volumetric_quality(value):
    if isinstance(value, str):
        text = value.strip().lower()
        if text.startswith("low"):
            return 16, "16"
        if text.startswith("high"):
            return 48, "4"
        if text.startswith("med"):
            return 32, "8"
        if text.isdigit():
            value = int(text)
        else:
            value = 32
    quality = _iyw_int(value, 32)
    if quality <= 16:
        return 16, "16"
    if quality >= 48:
        return 48, "4"
    return 32, "8"


def _iyw_rotate(vec, rot_deg):
    x, y, z = vec
    rx, ry, rz = (math.radians(_iyw_num(a)) for a in rot_deg)
    cx, sx = math.cos(rx), math.sin(rx)
    cy, sy = math.cos(ry), math.sin(ry)
    cz, sz = math.cos(rz), math.sin(rz)
    # Blender Euler XYZ: R = Rz * Ry * Rx.
    y, z = y * cx - z * sx, y * sx + z * cx
    x, z = x * cy + z * sy, -x * sy + z * cy
    x, y = x * cz - y * sz, x * sz + y * cz
    return x, y, z


def _iyw_rot_x(deg):
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return ((1.0, 0.0, 0.0), (0.0, c, -s), (0.0, s, c))


def _iyw_rot_y(deg):
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return ((c, 0.0, s), (0.0, 1.0, 0.0), (-s, 0.0, c))


def _iyw_rot_z(deg):
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return ((c, -s, 0.0), (s, c, 0.0), (0.0, 0.0, 1.0))


def _iyw_mat_mul(a, b):
    return tuple(
        tuple(sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3))
        for i in range(3)
    )


def _iyw_camera_rotation(rx, ry, rz):
    # YMM saved camera axes are X right, Y down, Z away.  The studio axes are
    # X right, Y up, Z toward the camera, so conjugate the camera basis by
    # diag(1, -1, 1).  Upstream camera-to-world is Ry * Rx * Rz.
    matrix = _iyw_mat_mul(
        _iyw_mat_mul(_iyw_rot_y(ry), _iyw_rot_x(-rx)),
        _iyw_rot_z(-rz),
    )
    sin_y = _iyw_clamp(-matrix[2][0], -1.0, 1.0)
    y = math.asin(sin_y)
    if abs(math.cos(y)) > 1e-6:
        x = math.atan2(matrix[2][1], matrix[2][2])
        z = math.atan2(matrix[1][0], matrix[0][0])
    else:
        x = math.atan2(-matrix[1][2], matrix[1][1])
        z = 0.0
    return (math.degrees(x), math.degrees(y), math.degrees(z))


def _iyw_fov_lens(fov, camera):
    fov = _iyw_num(fov, _IYW_DEFAULT_FOV)
    if fov < 0.1 or fov > 179.9:
        fov = _IYW_DEFAULT_FOV
    sensor = _iyw_num(camera.get("sensor_width", 36.0), 36.0)
    if sensor <= 0.0:
        sensor = 36.0
    return sensor / (2.0 * math.tan(math.radians(fov) * 0.5))


def _iyw_hdri_path(value, root):
    if not isinstance(value, str) or not value.strip():
        return None
    path = Path(value).expanduser()
    if not path.is_absolute():
        path = (Path(root) if root is not None else Path.cwd()) / path
    try:
        path = path.resolve()
    except OSError:
        return None
    return str(path) if path.is_file() else None


def _iyw_color_value(shape, key, default, frame):
    value = iy_value(shape, key, default, frame)
    return iy_color(default if value is None or value == "" else value)


def _iyw_light_name(shape, index):
    for key in ("Name", "Label", "DisplayName"):
        value = shape.get(key)
        if isinstance(value, str) and value:
            return value
    return "D3D11光源" if index == 1 else f"D3D11光源 {index}"


def _iyw_apply_light(spec, shape, frame, transform):
    kind = _iyw_light_kind(iy_value(shape, "LightType", 0, frame))
    location = _iyw_vec3(transform.get("location") if isinstance(transform, dict) else None)
    rotation = _iyw_vec3(transform.get("rotation") if isinstance(transform, dict) else None)
    intensity = max(0.0, _iyw_num(iy_value(shape, "Intensity", 1.0, frame), 1.0))
    direction = (
        _iyw_num(iy_value(shape, "DirectionX", 0.3, frame), 0.3),
        -_iyw_num(iy_value(shape, "DirectionY", -0.7, frame), -0.7),
        _iyw_num(iy_value(shape, "DirectionZ", -1.0, frame), -1.0),
    )
    direction = _iyw_rotate(direction, rotation)
    length = math.sqrt(sum(c * c for c in direction))
    if length < 1e-9:
        direction = _iyw_rotate((0.0, 1.0, 0.0), rotation)
        length = 1.0
    direction = tuple(c / length for c in direction)
    target = [location[i] + direction[i] for i in range(3)]

    color = _iyw_color_value(shape, "LightColor", "#FFFFFFFF", frame)
    lights = spec.setdefault("lights", [])
    light = {
        "name": _iyw_light_name(shape, len(lights) + 1),
        "type": kind,
        "location": list(location),
        "energy": intensity * (3.0 if kind == "sun" else 1000.0),
        "color": color,
        "shadow": _iyw_bool(iy_value(shape, "CastShadow", False, frame), False),
    }
    if kind == "sun":
        light["angle"] = 0.526
        light["target"] = target
    elif kind == "point":
        light["radius"] = 0.25
        light["range"] = max(0.0, _iyw_num(iy_value(shape, "Range", 5000.0, frame), 5000.0)) / 100.0
    elif kind == "spot":
        inner = _iyw_clamp(_iyw_num(iy_value(shape, "SpotInnerAngle", 15.0, frame), 15.0), 0.0, 89.5)
        outer = _iyw_clamp(_iyw_num(iy_value(shape, "SpotOuterAngle", 30.0, frame), 30.0), 0.1, 89.5)
        if inner > outer:
            inner = outer
        light["radius"] = 0.25
        light["range"] = max(0.0, _iyw_num(iy_value(shape, "Range", 5000.0, frame), 5000.0)) / 100.0
        light["spot_size"] = _iyw_clamp(outer * 2.0, 0.1, 180.0)
        light["spot_blend"] = _iyw_clamp((outer - inner) / max(outer, 1e-6), 0.0, 1.0)
        light["target"] = target
    else:
        width = max(0.01, _iyw_num(iy_value(shape, "AreaWidth", 200.0, frame), 200.0) / 100.0)
        height = max(0.01, _iyw_num(iy_value(shape, "AreaHeight", 200.0, frame), 200.0) / 100.0)
        outer = _iyw_clamp(_iyw_num(iy_value(shape, "AreaOuterAngle", 70.0, frame), 70.0), 0.0, 180.0)
        light.update(
            shape="RECTANGLE",
            size=width,
            size_y=height,
            spread=outer,
            range=max(0.0, _iyw_num(iy_value(shape, "Range", 5000.0, frame), 5000.0)) / 100.0,
            target=target,
        )
    lights.append(light)


def _iyw_apply_fog(spec, shape, frame):
    keys = ("EnableFog", "FogDensity", "FogColor", "FogStart", "FogEnd", "FogMode",
            "FogAnisotropy", "FogBackgroundBlend", "EnableGodRays")
    if not any(key in shape for key in keys):
        return
    enabled = _iyw_bool(iy_value(shape, "EnableFog", False, frame), False)
    density = _iyw_clamp(_iyw_num(iy_value(shape, "FogDensity", 25.0, frame), 25.0) / 100.0, 0.0, 1.0)
    start = max(0.0, _iyw_num(iy_value(shape, "FogStart", 800.0, frame), 800.0)) / 100.0
    end = max(start + 0.5, _iyw_num(iy_value(shape, "FogEnd", 4000.0, frame), 4000.0) / 100.0)
    fog = spec.setdefault("fog", {})
    fog.update(
        enabled=enabled,
        density=density,
        color=_iyw_color_value(shape, "FogColor", "#FFB8CCE0", frame),
        anisotropy=_iyw_clamp(_iyw_num(iy_value(shape, "FogAnisotropy", 0.65, frame), 0.65), -1.0, 1.0),
        size=_iyw_clamp(end * 2.0, 1.0, 1000.0),
    )


def iy_workbench(scene, options):
    shading = scene.display.shading
    shading.light = options['lighting']
    shading.color_type = options['color']
    shading.single_color = _s3d_items_color(options['single'])[:3]
    shading.show_shadows = options['shadows']
    shading.show_specular_highlight = options['specular']
    shading.show_cavity = options['cavity']
    shading.cavity_type = options['cavity_type']
    shading.curvature_ridge_factor = shading.cavity_ridge_factor = options['ridge']
    shading.curvature_valley_factor = shading.cavity_valley_factor = options['valley']
    shading.show_object_outline = options['outline']
    shading.object_outline_color = _s3d_items_color(options['outline_color'])[:3]
    shading.show_xray = options['alpha'] < 1
    shading.xray_alpha = options['alpha']
    shading.studiolight_rotate_z = math.radians(options['rotation'])
    scene.render.film_transparent = options['background'] == 'transparent'
    if options['background'] == 'solidcolor':
        shading.background_type = 'WORLD'
        scene.world.color = _s3d_items_color(options['background_color'])[:3]


def _iyw_apply_environment(spec, shape, frame, root):
    world = spec.setdefault("world", {})
    if shape.get('EnableSceneWind'):
        az = math.radians(iy_value(shape,'WindDirection',0,frame))
        el = math.radians(iy_value(shape,'WindElevation',0,frame))
        s = iy_value(shape,'WindStrength',1,frame)
        spec['wind'] = [s*math.sin(az)*math.cos(el), s*math.sin(el), s*math.cos(az)*math.cos(el)]
    override_env = _iyw_bool(iy_value(shape, "OverrideEnvironmentMap", True, frame), True)
    override_ibl = _iyw_bool(iy_value(shape, "OverrideIblAndAmbient", False, frame), False)
    if override_env or override_ibl:
        exposure = _iyw_clamp(_iyw_num(iy_value(shape, "EnvironmentExposure", 1.0, frame), 1.0), 0.0, 10.0)
        ibl = _iyw_clamp(_iyw_num(iy_value(shape, "IblIntensity", 0.65, frame), 0.65), 0.0, 5.0)
        hdri = _iyw_hdri_path(iy_value(shape, "EnvironmentMapPath", "", frame), root) if override_env else None
        if hdri is not None:
            world["hdri"] = hdri
            world.pop("color", None)
        else:
            world["color"] = _iyw_color_value(shape, "SkyColor", "#FFD6E2F3", frame)
            world.pop("hdri", None)
        world["strength"] = max(0.0, (exposure if override_env else 1.0) * (ibl if override_ibl else 1.0))
        world["rotation"] = _iyw_num(iy_value(shape, "EnvironmentRotation", 0.0, frame), 0.0) if override_env else 0.0
        world["background"] = _iyw_bool(iy_value(shape, "ShowSkybox", False, frame), False)

    _iyw_apply_fog(spec, shape, frame)
    _iyw_apply_volumetric(spec, shape, frame)

    if _iyw_bool(iy_value(shape, "OverrideRenderEngine", False, frame), False):
        engine = _iyw_engine(iy_value(shape, "RenderEngine", 0, frame))
        render = spec.setdefault("render", {})
        render["engine"] = engine
        if engine == 'workbench':
            def option(key, default):
                return iy_value(shape, 'Workbench'+key, default, frame)
            def enum(key, names):
                return _iyw_enum(option(key,0), names, names[0])
            spec['workbench'] = dict(
                lighting=enum('Lighting', ['studio','matcap','flat']).upper(),
                color={'texture':'TEXTURE','single':'SINGLE','objectrandom':'RANDOM'}.get(
                    enum('ColorMode',['texture','single','objectrandom','normal']), 'MATERIAL'),
                single=iy_color(option('SingleColor','#FFDCDCDC')), shadows=option('EnableShadow',True),
                specular=option('EnableSpecular',True), cavity=option('EnableCavity',True),
                cavity_type=enum('CavityType',['both','screen','world']).upper(),
                ridge=option('CavityRidge',.8), valley=option('CavityValley',.9),
                outline=option('EnableOutline',False), outline_color=iy_color(option('OutlineColor','#FF1A1A1A')),
                alpha=option('XRayAlpha',1), rotation=option('StudioRotation',0),
                background=enum('BackgroundMode',['transparent','solidcolor','skybox']),
                background_color=iy_color(option('BackgroundColor','#FF383838')))
        if engine == "cycles":
            render.update(
                samples=_iyw_clamp(_iyw_int(iy_value(shape, "CyclesRenderSamples", 64, frame), 64), 1, 1024),
                denoise=_iyw_bool(iy_value(shape, "CyclesEnableDenoise", True, frame), True),
                max_bounces=_iyw_clamp(_iyw_int(iy_value(shape, "CyclesMaxBounces", 4, frame), 4), 1, 64),
                diffuse_bounces=_iyw_clamp(_iyw_int(iy_value(shape, "CyclesMaxDiffuseBounces", 4, frame), 4), 0, 64),
                glossy_bounces=_iyw_clamp(_iyw_int(iy_value(shape, "CyclesMaxGlossyBounces", 4, frame), 4), 0, 64),
                transmission_bounces=_iyw_clamp(_iyw_int(iy_value(shape, "CyclesMaxTransmissionBounces", 8, frame), 8), 0, 64),
                transparent_bounces=_iyw_clamp(_iyw_int(iy_value(shape, "CyclesMaxTransparentBounces", 32, frame), 32), 0, 128),
                clamp_indirect=_iyw_clamp(_iyw_num(iy_value(shape, "CyclesClampIndirect", 10.0, frame), 10.0), 0.0, 100.0),
                filter_glossy=_iyw_clamp(_iyw_num(iy_value(shape, "CyclesFilterGlossy", 1.0, frame), 1.0), 0.0, 10.0),
                noise_threshold=_iyw_clamp(_iyw_num(iy_value(shape, "CyclesNoiseThreshold", 0.015, frame), 0.015), 0.0, 1.0),
                transparent_glass=_iyw_bool(iy_value(shape, "CyclesTransparentGlass", False, frame), False),
                motion_blur=_iyw_bool(iy_value(shape, "CyclesEnableMotionBlur", False, frame), False),
                motion_blur_shutter=_iyw_clamp(_iyw_num(iy_value(shape, "CyclesMotionBlurShutter", 0.5, frame), 0.5), 0.0, 1.0),
            )
        else:
            render["denoise"] = False


def _iyw_apply_volumetric(spec, shape, frame):
    if any(key in shape for key in ("VolumetricMaxDistance", "VolumetricQuality", "VolumetricIntensity")):
        environment = spec.setdefault("environment", {})
        end = _iyw_clamp(_iyw_num(iy_value(shape, "VolumetricMaxDistance", 4000.0, frame), 4000.0), 200.0, 20000.0) / 100.0
        start = max(0.0, _iyw_num(iy_value(shape, "FogStart", 800.0, frame), 800.0) / 100.0)
        if start >= end:
            start = max(0.0, end - 0.1)
        samples, tile = _iyw_volumetric_quality(iy_value(shape, "VolumetricQuality", 32, frame))
        environment.update(
            volumetric_start=start,
            volumetric_end=end,
            volumetric_samples=samples,
            volumetric_tile_size=tile,
        )
        fog_enabled = _iyw_bool(iy_value(shape, "EnableFog", False, frame), False)
        if fog_enabled and _iyw_fog_mode(iy_value(shape, "FogMode", 0, frame)) == 1:
            environment["volumetric_shadows"] = True


def _iyw_apply_atmosphere(spec, shape, frame):
    _iyw_apply_fog(spec, shape, frame)
    _iyw_apply_volumetric(spec, shape, frame)


def _iyw_apply_camera_path(spec, shape, frame):
    raw_keyframes = shape.get("Keyframes", shape.get("KeyFrames", shape.get("keyframes")))
    if not isinstance(raw_keyframes, list) or not raw_keyframes:
        return
    camera = spec.setdefault("camera", {})
    look_at = _iyw_bool(iy_value(shape, "LookAt", False, frame), False)
    keyframes = []
    for raw in raw_keyframes:
        if not isinstance(raw, dict):
            continue
        keyframe_frame = _iyw_num(iy_value(raw, "Frame", 0.0, frame), 0.0)
        x = _iyw_num(iy_value(raw, "X", 0.0, frame), 0.0)
        y = _iyw_num(iy_value(raw, "Y", 0.0, frame), 0.0)
        z = _iyw_num(iy_value(raw, "Z", 0.0, frame), 0.0)
        rx = _iyw_num(iy_value(raw, "RotationX", 0.0, frame), 0.0)
        ry = _iyw_num(iy_value(raw, "RotationY", 0.0, frame), 0.0)
        rz = _iyw_num(iy_value(raw, "RotationZ", 0.0, frame), 0.0)
        fov = _iyw_num(iy_value(raw, "Fov", _IYW_DEFAULT_FOV, frame), _IYW_DEFAULT_FOV)
        if look_at:
            tx = _iyw_num(iy_value(raw, "TargetX", 0.0, frame), 0.0)
            ty = _iyw_num(iy_value(raw, "TargetY", 0.0, frame), 0.0)
            tz = _iyw_num(iy_value(raw, "TargetZ", _IYW_PERSPECTIVE_DISTANCE, frame), _IYW_PERSPECTIVE_DISTANCE)
            dx = tx - x
            dy = ty - y
            dz = z - tz - _IYW_PERSPECTIVE_DISTANCE
            squared = dx * dx + dy * dy + dz * dz
            if squared > 1e-9 and math.isfinite(squared):
                length = math.sqrt(squared)
                rx = -math.degrees(math.asin(_iyw_clamp(dy / length, -1.0, 1.0)))
                ry = math.degrees(math.atan2(dx, -dz))
        keyframes.append({
            "frame": keyframe_frame,
            "location": [x / 100.0, -y / 100.0, (_IYW_PERSPECTIVE_DISTANCE - z) / 100.0],
            "rotation": list(_iyw_camera_rotation(rx, ry, rz)),
            "lens": _iyw_fov_lens(fov, camera),
        })
    if not keyframes:
        return
    keyframes.sort(key=lambda item: item["frame"])
    unique = []
    for item in keyframes:
        if unique and abs(item["frame"] - unique[-1]["frame"]) < 1e-9:
            unique[-1] = item
        else:
            unique.append(item)
    first = unique[0]
    camera["location"] = list(first["location"])
    camera["rotation"] = list(first["rotation"])
    camera.pop("target", None)
    camera["lens"] = first["lens"]
    camera.pop("path", None)
    if len(unique) > 1:
        camera["path"] = [
            {
                "frame": item["frame"],
                "location": list(item["location"]),
                "rotation": list(item["rotation"]),
                "lens": item["lens"],
            }
            for item in unique
        ]


def _iyw_apply_dof(spec, shape, frame):
    camera = spec.setdefault("camera", {})
    focus_distance = max(0.001, _iyw_num(iy_value(shape, "FocusDistance", 1000.0, frame), 1000.0) / 100.0)
    aperture = max(0.0, _iyw_num(iy_value(shape, "Aperture", 30.0, frame), 30.0))
    focus_range = max(1.0, _iyw_num(iy_value(shape, "FocusRange", 100.0, frame), 100.0))
    near = max(0.0, _iyw_num(iy_value(shape, "NearBlurScale", 100.0, frame), 100.0))
    far = max(0.0, _iyw_num(iy_value(shape, "FarBlurScale", 100.0, frame), 100.0))
    max_blur = max(0.0, _iyw_num(iy_value(shape, "MaxBlur", 15.0, frame), 15.0))
    effective = aperture * (100.0 / focus_range) * (max_blur / 15.0) * ((near + far) / 200.0)
    fstop = 1000.0 if effective <= 1e-9 else _iyw_clamp(2.8 * 30.0 / effective, 0.1, 1000.0)
    blades = _iyw_clamp(_iyw_int(iy_value(shape, "ApertureBlades", 0, frame), 0), 0, 16)
    rotation = _iyw_num(iy_value(shape, "ApertureRotation", 0.0, frame), 0.0)
    ratio = _iyw_clamp(_iyw_num(iy_value(shape, "AnamorphicRatio", 1.0, frame), 1.0), 0.01, 100.0)
    dof = camera.get("dof")
    if not isinstance(dof, dict):
        dof = {}
    dof.update(
        enabled=True,
        fstop=fstop,
        focus_distance=focus_distance,
        blades=blades,
        rotation=rotation,
        ratio=ratio,
    )
    camera["dof"] = dof


def iy_world(spec, shape, frame, transform, root):
    """Mutate a studio scene spec with one YMM world/light/camera/atmosphere/DOF shape."""
    if not isinstance(spec, dict):
        raise ValueError("spec must be an object")
    if not isinstance(shape, dict):
        return spec
    parameter, parent = _iyw_unwrap(shape)
    if not isinstance(transform, dict):
        transform = {}
    kind = _iyw_kind(parameter, parent)
    if kind == "light":
        _iyw_apply_light(spec, parameter, frame, transform)
    elif kind == "environment":
        _iyw_apply_environment(spec, parameter, frame, root)
    elif kind == "atmosphere":
        _iyw_apply_atmosphere(spec, parameter, frame)
    elif kind == "camera_path":
        _iyw_apply_camera_path(spec, parameter, frame)
    elif kind == "dof":
        _iyw_apply_dof(spec, parameter, frame)
    return spec


