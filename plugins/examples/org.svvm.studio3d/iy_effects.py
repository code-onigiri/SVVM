"""Iyahon D3D effect compatibility for SVVM Studio 3D.

Public entry point: iy_effect(spec, item, effect, frame, root) -> bool
Pure Python (no top-level bpy). Uses the host-provided iy_value/iy_color helpers.
"""

import copy
import math
from pathlib import Path


_IY_EFFECTS_KINDS = {
    "cubed3dvideoeffect": "cube",
    "cubed3deffect": "cube",
    "cube": "cube",
    "d3d立方体": "cube",
    "sphered3dvideoeffect": "sphere",
    "sphered3deffect": "sphere",
    "sphere": "sphere",
    "d3d球": "sphere",
    "extrusiond3dvideoeffect": "extrusion",
    "extrusiond3deffect": "extrusion",
    "extrusion": "extrusion",
    "d3d押し出し": "extrusion",
    "d3dmaterialvideoeffect": "material",
    "material": "material",
    "d3dマテリアル": "material",
    "particled3dvideoeffect": "particles",
    "particled3deffect": "particles",
    "particle": "particles",
    "particles": "particles",
    "d3dパーティクル": "particles",
    "d3dmodifiervideoeffect": "modifiers",
    "modifiervideoeffect": "modifiers",
    "modifier": "modifiers",
    "modifiers": "modifiers",
    "d3dモディファイア": "modifiers",
    "d3dcenterpointvideoeffect": "center",
    "centerpoint": "center",
    "center": "center",
    "d3d中心位置": "center",
    "d3dmeshdeformvideoeffect": "mesh_deform",
    "meshdeformvideoeffect": "mesh_deform",
    "meshdeform": "mesh_deform",
    "deform": "mesh_deform",
    "d3dメッシュ変形": "mesh_deform",
    "d3doutlinevideoeffect": "outline",
    "outline": "outline",
    "d3d縁取り": "outline",
    "d3drandomplacementvideoeffect": "random_placement",
    "randomplacementvideoeffect": "random_placement",
    "randomplacement": "random_placement",
    "d3dランダム配置": "random_placement",
}

_IY_EFFECTS_PRESET_NAMES = {
    "custom": 0, "カスタム": 0,
    "plastic": 1, "プラスチック": 1,
    "metal": 2, "金属": 2,
    "chrome": 3, "クローム": 3,
    "gold": 4, "ゴールド": 4,
    "matte": 5, "マット": 5,
    "carpaint": 6, "カーペイント": 6,
    "emissive": 7, "自己発光": 7,
    "glass": 8, "ガラス": 8,
    "shadowcatcher": 9, "シャドウキャッチャー": 9,
    "subsurfaceskin": 10, "サブサーフェス": 10,
    "velvet": 11, "ベルベット": 11,
    "brushedanisometal": 12, "異方性ブラシメタル": 12,
}


def _iy_effects_norm(value):
    return "".join(ch for ch in str(value).strip().lower() if ch not in " _-()（）")


def _iy_effects_enum(value, default, names):
    if isinstance(value, bool) or value is None:
        return default
    if isinstance(value, (int, float)):
        return int(round(value))
    if isinstance(value, str):
        text = value.strip()
        try:
            return int(text)
        except ValueError:
            pass
        return names.get(_iy_effects_norm(text), default)
    return default


def _iy_effects_effect_kind(effect):
    if not isinstance(effect, dict):
        raise ValueError("effect must be an object")
    raw = effect.get("$type")
    if raw is None:
        raw = effect.get("type", effect.get("Type", effect.get("EffectType")))
    if isinstance(raw, dict):
        raw = raw.get("$type", raw.get("type", raw.get("Name")))
    if not isinstance(raw, str) or not raw.strip():
        return None
    short = raw.split(",", 1)[0].strip().rsplit(".", 1)[-1]
    return _IY_EFFECTS_KINDS.get(_iy_effects_norm(short))


def _iy_effects_num(effect, key, default, frame, minimum=None, maximum=None):
    raw = iy_value(effect, key, default, frame)
    if raw is None:
        raw = default
    if isinstance(raw, bool):
        raise ValueError(f"iy_effect.{key} must be a number")
    try:
        value = float(raw)
    except (TypeError, ValueError):
        raise ValueError(f"iy_effect.{key} must be a number") from None
    if not math.isfinite(value):
        raise ValueError(f"iy_effect.{key} must be finite")
    if minimum is not None:
        value = max(minimum, value)
    if maximum is not None:
        value = min(maximum, value)
    return value


def _iy_effects_int(effect, key, default, frame, minimum=None, maximum=None):
    value = int(round(_iy_effects_num(effect, key, default, frame)))
    if minimum is not None:
        value = max(minimum, value)
    if maximum is not None:
        value = min(maximum, value)
    return value


def _iy_effects_bool(effect, key, default, frame):
    raw = iy_value(effect, key, default, frame)
    if raw is None:
        return default
    if isinstance(raw, bool):
        return raw
    if isinstance(raw, (int, float)):
        return raw != 0
    if isinstance(raw, str):
        text = raw.strip().lower()
        if text in ("true", "1", "yes", "on"):
            return True
        if text in ("false", "0", "no", "off", ""):
            return False
    raise ValueError(f"iy_effect.{key} must be a boolean")


def _iy_effects_enum_field(effect, key, default, frame, names):
    return _iy_effects_enum(iy_value(effect, key, default, frame), default, names)


def _iy_effects_color(effect, key, default_ymm, frame):
    if key in effect and effect.get(key) is not None:
        raw = iy_value(effect, key, default_ymm, frame)
    else:
        raw = default_ymm
    if not isinstance(raw, str) or not raw.strip():
        raw = default_ymm
    return iy_color(raw)


def _iy_effects_path(root, value):
    if not isinstance(value, str) or not value.strip():
        return None
    path = Path(value.strip()).expanduser()
    if not path.is_absolute():
        path = Path(root) / path
    return str(path.resolve())


def _iy_effects_target(item):
    name = item.get("name") if isinstance(item, dict) else None
    if not isinstance(name, str) or not name:
        raise ValueError("iy_effect item must be a dict with a non-empty name")
    return name


def _iy_effects_append(spec, entry):
    effects = spec.setdefault("effects", [])
    if not isinstance(effects, list):
        raise ValueError("spec['effects'] must be a list")
    effects.append(entry)


def _iy_effects_plugin_vec(x, y, z):
    # YMM world: +X right, +Y down, +Z toward camera.
    # Blender plugin: +X right, +Y up, +Z toward camera.
    return [float(x), -float(y), float(z)]


def _iy_effects_plugin_rot(x, y, z):
    # Rotation vector under Y flip: (-x, +y, -z).
    return [float(-x), float(y), float(-z)]


def _iy_effects_linear_to_srgb_hex(r, g, b, a=1.0):
    def conv(c):
        c = min(1.0, max(0.0, float(c)))
        s = 12.92 * c if c <= 0.0031308 else 1.055 * (c ** (1.0 / 2.4)) - 0.055
        return int(round(min(1.0, max(0.0, s)) * 255))
    return f"#{conv(r):02x}{conv(g):02x}{conv(b):02x}{int(round(min(1.0, max(0.0, a)) * 255)):02x}"


def _iy_effects_srgb_to_hex(r, g, b, a=1.0):
    def conv(c):
        return int(round(min(1.0, max(0.0, float(c))) * 255))
    return f"#{conv(r):02x}{conv(g):02x}{conv(b):02x}{conv(a):02x}"


def _iy_effects_material(effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    preset = _iy_effects_enum_field(effect, "Preset", 0, frame, _IY_EFFECTS_PRESET_NAMES)
    metallic = _iy_effects_num(effect, "Metallic", 0.0, frame, 0.0, 1.0)
    roughness = _iy_effects_num(effect, "Roughness", 0.35, frame, 0.04, 1.0)
    clearcoat = _iy_effects_num(effect, "Clearcoat", 0.0, frame, 0.0, 1.0)
    transmission = _iy_effects_num(effect, "Transmission", 0.0, frame, 0.0, 1.0)
    ior = _iy_effects_num(effect, "Ior", 1.45, frame, 1.0, 2.5)
    subsurface = _iy_effects_num(effect, "Subsurface", 0.0, frame, 0.0, 1.0)
    sheen = _iy_effects_num(effect, "Sheen", 0.0, frame, 0.0, 1.0)
    anisotropic = _iy_effects_num(effect, "Anisotropic", 0.0, frame, 0.0, 1.0)
    anisotropic_rotation = _iy_effects_num(effect, "AnisotropicRotation", 0.0, frame)
    shadow_catcher = _iy_effects_bool(effect, "ShadowCatcher", False, frame)
    subsurface_color = _iy_effects_color(effect, "SubsurfaceColor", "#FFFF825A", frame)
    tint = _iy_effects_color(effect, "TintColor", "#FFFFFFFF", frame)
    emissive_color = _iy_effects_color(effect, "EmissiveColor", "#FFFFFFFF", frame)
    emissive_intensity = _iy_effects_num(effect, "EmissiveIntensity", 0.0, frame, 0.0)
    normal_map = _iy_effects_path(root, iy_value(effect, "NormalMapPath", "", frame))
    normal_strength = _iy_effects_num(effect, "NormalStrength", 1.0, frame, 0.0, 5.0)
    roughness_map = _iy_effects_path(root, iy_value(effect, "RoughnessMapPath", "", frame))
    uv_scale = _iy_effects_num(effect, "UvScale", 1.0, frame, 0.05, 100.0)

    if preset == 1:  # Plastic
        metallic, roughness, clearcoat, tint = 0.0, 0.28, 0.15, "#ffffffff"
    elif preset == 2:  # Metal
        metallic, roughness, clearcoat = 0.95, 0.28, 0.0
        tint = _iy_effects_linear_to_srgb_hex(0.92, 0.94, 0.96, 1.0)
    elif preset == 3:  # Chrome
        metallic, roughness, clearcoat, tint = 1.0, 0.06, 0.0, "#ffffffff"
    elif preset == 4:  # Gold
        metallic, roughness, clearcoat = 1.0, 0.18, 0.0
        tint = _iy_effects_linear_to_srgb_hex(1.0, 0.78, 0.34, 1.0)
    elif preset == 5:  # Matte
        metallic, roughness, clearcoat, tint = 0.0, 0.88, 0.0, "#ffffffff"
    elif preset == 6:  # CarPaint
        metallic, roughness, clearcoat, tint = 0.45, 0.32, 1.0, "#ffffffff"
    elif preset == 7:  # Emissive
        metallic, roughness, clearcoat, transmission, tint = 0.0, 0.50, 0.0, 0.0, "#ffffffff"
        emissive_intensity = max(emissive_intensity, 2.5)
    elif preset == 8:  # Glass
        metallic, roughness, clearcoat, transmission, ior, tint = 0.0, 0.05, 0.0, 1.0, 1.45, "#ffffffff"
    elif preset == 9:  # ShadowCatcher
        shadow_catcher, metallic, roughness = True, 0.0, 0.90
    elif preset == 10:  # SubsurfaceSkin
        metallic, roughness, clearcoat, subsurface = 0.0, 0.42, 0.12, 0.75
        subsurface_color = _iy_effects_linear_to_srgb_hex(1.0, 0.25, 0.12, 1.0)
        tint = "#ffffffff"
    elif preset == 11:  # Velvet
        metallic, roughness, clearcoat, sheen, tint = 0.0, 0.78, 0.0, 0.85, "#ffffffff"
    elif preset == 12:  # BrushedAnisoMetal
        metallic, roughness, clearcoat, anisotropic = 1.0, 0.25, 0.0, 0.85
        tint = _iy_effects_linear_to_srgb_hex(0.90, 0.92, 0.95, 1.0)

    item["roughness"] = roughness
    item["metallic"] = metallic
    _iy_effects_append(spec, {
        "type": "iy_material",
        "target": target,
        "preset": preset,
        "metallic": metallic,
        "roughness": roughness,
        "clearcoat": clearcoat,
        "transmission": transmission,
        "ior": ior,
        "subsurface": subsurface,
        "subsurface_color": subsurface_color,
        "sheen": sheen,
        "anisotropic": anisotropic,
        "anisotropic_rotation": anisotropic_rotation,
        "shadow_catcher": shadow_catcher,
        "tint": tint,
        "emissive_color": emissive_color,
        "emissive_intensity": emissive_intensity,
        "normal_map": normal_map,
        "normal_strength": normal_strength,
        "roughness_map": roughness_map,
        "uv_scale": uv_scale,
    })


def _iy_effects_cube_sphere(kind, effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    item_type = item.get("type")
    if item_type not in ("plane", "image", "cube", "sphere") and "image" not in item:
        return False
    if "image" in item:
        item["texture"] = _iy_effects_path(root, item.pop("image"))
    item["type"] = kind
    if kind == "cube":
        depth_px = _iy_effects_num(effect, "DepthScale", 100.0, frame, 0.0)
        depth = depth_px / 100.0
    else:
        depth = _iy_effects_num(effect, "DepthScale", 1.0, frame, 0.0)
    light = _iy_effects_num(effect, "LightIntensity", 0.5, frame, 0.0, 1.0)
    _iy_effects_append(spec, {
        "type": "iy_cube" if kind == "cube" else "iy_sphere",
        "target": target,
        "depth_scale": depth,
        "light_intensity": light,
    })
    return True


def _iy_effects_extrusion(effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    thickness_px = _iy_effects_num(effect, "Thickness", 100.0, frame, 0.0)
    thickness = thickness_px / 100.0
    render_mode = _iy_effects_enum_field(effect, "RenderMode", 0, frame, {
        "raymarch": 0, "レイマーチング": 0, "mesh3d": 1, "3dメッシュ作成": 1,
    })
    light = _iy_effects_num(effect, "LightIntensity", 0.5, frame, 0.0, 1.0)
    alpha_threshold = _iy_effects_num(effect, "AlphaThreshold", 0.99, frame, 0.001, 1.0)
    fill_alpha = _iy_effects_bool(effect, "FillAlpha", True, frame)
    side_type = _iy_effects_enum_field(effect, "SideType", 1, frame, {
        "image": 1, "画像": 1, "solid": 2, "単色": 2,
    })
    attenuation = _iy_effects_num(effect, "Attenuation", 0.0, frame, 0.0, 100.0) / 100.0
    side_color = _iy_effects_color(effect, "SideColor", "#FFFFFFFF", frame)
    if item.get("type") == "text":
        font_scale = item.get("scale", 1.0)
        if isinstance(font_scale, (list, tuple)):
            font_scale = font_scale[0] if font_scale else 1.0
        if isinstance(font_scale, bool) or not isinstance(font_scale, (int, float)) or abs(font_scale) < 1e-6:
            font_scale = 1.0
        item["extrude"] = thickness / (2.0 * abs(float(font_scale)))
    _iy_effects_append(spec, {
        "type": "iy_extrusion",
        "target": target,
        "thickness": thickness,
        "render_mode": render_mode,
        "light_intensity": light,
        "alpha_threshold": alpha_threshold,
        "fill_alpha": fill_alpha,
        "side_type": side_type,
        "attenuation": attenuation,
        "side_color": side_color,
    })


def _iy_effects_particle_presets():
    def preset(**kw):
        base = {
            "emitter_shape": 0, "emitter_size": [800.0, 500.0, 400.0],
            "emission_mode": 0, "lifetime": 3.5, "life_random": 0.35,
            "burst_stagger": 0.05, "speed": 90.0, "speed_random": 0.40,
            "spread": 180.0, "emit_dir": [0.0, 1.0, 0.0],
            "gravity": [0.0, 60.0, 0.0], "drag": 0.25,
            "turbulence_strength": 45.0, "turbulence_freq": 0.8,
            "flutter_strength": 15.0, "size_base": 40.0, "size_random": 0.45,
            "size_start_mul": 1.0, "size_end_mul": 0.6, "aspect_ratio": 1.0,
            "velocity_stretch": 1.0, "rotation_speed": 90.0,
            "fade_in": 0.15, "fade_out": 0.30, "twinkle": 0.0,
            "shape_mode": 6, "orientation_mode": 2, "blend_mode": 0,
            "color_start": [1.0, 1.0, 1.0, 1.0], "color_end": [1.0, 1.0, 1.0, 1.0],
            "hue": 0.0, "emissive": 0.0, "lighting": 0.5,
            "use_source_color": False, "prewarm": True, "show_original": False,
            "burst": False, "source_alpha": False,
        }
        base.update(kw)
        return base

    return {
        1: preset(  # Snow
            emitter_size=[1600.0, 900.0, 1000.0], lifetime=5.5, speed=35.0,
            speed_random=0.45, spread=45.0, emit_dir=[0.15, 1.0, 0.0],
            gravity=[10.0, 95.0, 0.0], drag=0.6, turbulence_strength=55.0,
            turbulence_freq=0.65, flutter_strength=28.0, size_base=18.0,
            size_random=0.55, size_start_mul=0.9, size_end_mul=0.8,
            shape_mode=0, orientation_mode=0, blend_mode=0,
            color_start=[0.95, 0.98, 1.0, 0.92], color_end=[0.85, 0.93, 1.0, 0.85],
            emissive=0.45, lighting=0.35, fade_in=0.15, fade_out=0.25,
        ),
        2: preset(  # Sakura
            emitter_size=[1600.0, 900.0, 900.0], lifetime=5.0, speed=75.0,
            speed_random=0.40, spread=55.0, emit_dir=[0.6, 0.7, 0.1],
            gravity=[35.0, 110.0, 0.0], drag=0.8, turbulence_strength=70.0,
            turbulence_freq=1.1, flutter_strength=42.0, rotation_speed=190.0,
            size_base=24.0, size_random=0.35, size_start_mul=1.0, size_end_mul=0.9,
            shape_mode=3, orientation_mode=2, blend_mode=0,
            color_start=[1.0, 0.74, 0.85, 0.96], color_end=[1.0, 0.88, 0.93, 0.90],
            hue=0.04, emissive=0.25, lighting=0.55, fade_in=0.12, fade_out=0.22,
        ),
        3: preset(  # Confetti
            emitter_size=[1400.0, 600.0, 800.0], lifetime=4.2, speed=120.0,
            speed_random=0.45, spread=75.0, emit_dir=[0.0, 1.0, 0.0],
            gravity=[0.0, 160.0, 0.0], drag=0.9, turbulence_strength=50.0,
            turbulence_freq=1.3, flutter_strength=55.0, rotation_speed=320.0,
            size_base=22.0, size_random=0.35, aspect_ratio=0.58,
            shape_mode=7, orientation_mode=2, blend_mode=0,
            color_start=[1.0, 0.28, 0.35, 1.0], color_end=[1.0, 0.82, 0.20, 1.0],
            hue=1.0, emissive=0.2, lighting=0.7, fade_in=0.08, fade_out=0.18,
        ),
        4: preset(  # Sparks
            emitter_shape=5, emitter_size=[40.0, 40.0, 40.0], lifetime=1.6,
            speed=520.0, speed_random=0.55, spread=110.0, emit_dir=[0.0, -1.0, 0.0],
            gravity=[0.0, 420.0, 0.0], drag=0.45, turbulence_strength=25.0,
            turbulence_freq=2.2, flutter_strength=0.0, size_base=14.0,
            size_random=0.45, size_start_mul=1.1, size_end_mul=0.25,
            velocity_stretch=2.4, shape_mode=4, orientation_mode=1, blend_mode=1,
            color_start=[1.0, 0.88, 0.45, 1.0], color_end=[1.0, 0.22, 0.04, 0.85],
            hue=0.06, emissive=2.2, lighting=0.0, fade_in=0.04, fade_out=0.40,
        ),
        5: preset(  # Fireflies
            emitter_size=[1400.0, 800.0, 900.0], lifetime=4.8, speed=30.0,
            speed_random=0.50, spread=180.0, emit_dir=[0.0, -1.0, 0.0],
            gravity=[0.0, -12.0, 0.0], drag=0.5, turbulence_strength=85.0,
            turbulence_freq=0.9, flutter_strength=25.0, size_base=26.0,
            size_random=0.50, size_start_mul=0.8, size_end_mul=0.8, twinkle=0.75,
            shape_mode=0, orientation_mode=0, blend_mode=1,
            color_start=[0.75, 1.0, 0.35, 0.95], color_end=[1.0, 0.82, 0.25, 0.85],
            hue=0.12, emissive=1.6, lighting=0.0, fade_in=0.22, fade_out=0.30,
        ),
        6: preset(  # Rain
            emitter_shape=4, emitter_size=[1800.0, 900.0, 1100.0], lifetime=1.1,
            speed=1400.0, speed_random=0.20, spread=4.0, emit_dir=[0.08, 1.0, 0.0],
            gravity=[0.0, 600.0, 0.0], drag=0.0, turbulence_strength=4.0,
            turbulence_freq=1.0, flutter_strength=15.0, size_base=16.0,
            size_random=0.25, velocity_stretch=4.5, shape_mode=4,
            orientation_mode=1, blend_mode=0,
            color_start=[0.72, 0.86, 1.0, 0.55], color_end=[0.82, 0.92, 1.0, 0.35],
            emissive=0.35, lighting=0.25, fade_in=0.05, fade_out=0.15,
        ),
        7: preset(  # Stardust
            emitter_shape=1, emitter_size=[1200.0, 800.0, 800.0], lifetime=4.0,
            speed=40.0, speed_random=0.60, spread=180.0, emit_dir=[0.0, -1.0, 0.0],
            gravity=[0.0, -15.0, 0.0], drag=0.4, turbulence_strength=45.0,
            turbulence_freq=0.7, flutter_strength=15.0, rotation_speed=80.0,
            twinkle=0.85, size_base=24.0, size_random=0.55, shape_mode=2,
            orientation_mode=0, blend_mode=1,
            color_start=[0.65, 0.85, 1.0, 1.0], color_end=[1.0, 0.72, 0.96, 0.90],
            hue=0.35, emissive=1.9, lighting=0.0, fade_in=0.20, fade_out=0.30,
        ),
        8: preset(  # Smoke
            emitter_shape=1, emitter_size=[140.0, 80.0, 140.0], lifetime=3.8,
            speed=95.0, speed_random=0.30, spread=28.0, emit_dir=[0.0, -1.0, 0.0],
            gravity=[8.0, -55.0, 0.0], drag=0.55, turbulence_strength=60.0,
            turbulence_freq=0.7, flutter_strength=15.0, rotation_speed=45.0,
            size_base=85.0, size_random=0.35, size_start_mul=0.45, size_end_mul=2.1,
            shape_mode=0, orientation_mode=0, blend_mode=0,
            color_start=[0.86, 0.88, 0.92, 0.42], color_end=[0.65, 0.68, 0.74, 0.20],
            emissive=0.05, lighting=0.75, fade_in=0.18, fade_out=0.45,
        ),
        9: preset(  # BurstExplosion
            emitter_shape=2, emitter_size=[30.0, 30.0, 30.0], emission_mode=1,
            lifetime=2.2, life_random=0.30, burst_stagger=0.06, speed=620.0,
            speed_random=0.45, spread=180.0, emit_dir=[0.0, -1.0, 0.0],
            gravity=[0.0, 240.0, 0.0], drag=1.6, turbulence_strength=25.0,
            turbulence_freq=1.8, flutter_strength=15.0, size_base=24.0,
            size_random=0.45, size_start_mul=1.25, size_end_mul=0.15,
            velocity_stretch=1.6, shape_mode=4, orientation_mode=1, blend_mode=1,
            color_start=[1.0, 0.92, 0.55, 1.0], color_end=[1.0, 0.20, 0.05, 0.90],
            hue=0.08, emissive=2.5, lighting=0.0, fade_in=0.02, fade_out=0.45,
            prewarm=False, burst=True,
        ),
        10: preset(  # DissolveSource
            emitter_shape=6, emitter_size=[0.0, 0.0, 16.0], emission_mode=1,
            lifetime=2.4, life_random=0.35, burst_stagger=0.35, speed=140.0,
            speed_random=0.50, spread=85.0, emit_dir=[0.4, -0.8, 0.2],
            gravity=[30.0, -90.0, 0.0], drag=0.5, turbulence_strength=65.0,
            turbulence_freq=1.4, flutter_strength=15.0, rotation_speed=180.0,
            size_base=16.0, size_random=0.40, size_start_mul=1.0, size_end_mul=0.1,
            shape_mode=0, orientation_mode=0, blend_mode=0, use_source_color=True,
            color_start=[1.0, 1.0, 1.0, 1.0], color_end=[1.0, 1.0, 1.0, 1.0],
            emissive=0.25, lighting=0.4, fade_in=0.05, fade_out=0.35,
            prewarm=False, burst=True, source_alpha=True,
        ),
    }


_IY_EFFECTS_PARTICLE_PRESETS = None


def _iy_effects_particle_emit_dir(pitch_deg, yaw_deg, roll_deg):
    pitch = math.radians(pitch_deg)
    yaw = math.radians(yaw_deg)
    roll = math.radians(roll_deg)
    cp = math.cos(pitch)
    x = math.sin(yaw) * cp
    y = -math.sin(pitch)
    z = math.cos(yaw) * cp
    cr, sr = math.cos(roll), math.sin(roll)
    dx, dy, dz = x * cr - y * sr, x * sr + y * cr, z
    length = math.sqrt(dx * dx + dy * dy + dz * dz)
    if length <= 1e-6:
        dx, dy, dz = 0.0, 1.0, 0.0
    else:
        dx, dy, dz = dx / length, dy / length, dz / length
    return _iy_effects_plugin_vec(dx, dy, dz)


def _iy_effects_particles(effect, item, spec, frame, root):
    global _IY_EFFECTS_PARTICLE_PRESETS
    if _IY_EFFECTS_PARTICLE_PRESETS is None:
        _IY_EFFECTS_PARTICLE_PRESETS = _iy_effects_particle_presets()
    target = _iy_effects_target(item)
    preset = _iy_effects_enum_field(effect, "Preset", 0, frame, {
        "custom": 0, "カスタム": 0, "snow": 1, "雪": 1, "sakura": 2, "桜吹雪": 2,
        "confetti": 3, "紙吹雪": 3, "sparks": 4, "火花": 4, "fireflies": 5, "ホタル": 5,
        "rain": 6, "雨": 6, "stardust": 7, "星屑": 7, "smoke": 8, "煙": 8,
        "bursteexplosion": 9, "burstexplosion": 9, "爆発": 9,
        "dissolvesource": 10, "粒子化": 10,
    })
    count = _iy_effects_int(effect, "ParticleCount", 150, frame, 1, 50000)
    time_scale = _iy_effects_num(effect, "TimeScale", 100.0, frame, 0.0, 1000.0) / 100.0
    size_scale = max(0.05, _iy_effects_num(effect, "SizeScale", 100.0, frame, 1.0, 1000.0) / 100.0)
    area_scale = max(0.05, _iy_effects_num(effect, "AreaScale", 100.0, frame, 1.0, 1000.0) / 100.0)
    show_original = _iy_effects_bool(effect, "ShowOriginal", False, frame)
    cast_shadow = _iy_effects_bool(effect, "CastShadow", False, frame)
    seed = int(max(0.0, _iy_effects_num(effect, "Seed", 1.0, frame))) & 0xFFFFFFFF
    prewarm = _iy_effects_bool(effect, "Prewarm", True, frame)
    use_source_in_preset = _iy_effects_bool(effect, "UseSourceItemInPreset", False, frame)
    affect_wind = _iy_effects_bool(effect, "AffectBySceneWind", True, frame)
    fps = getattr(frame, "fps", None)
    if not isinstance(fps, (int, float)) or not fps or fps <= 0:
        fps = 30.0

    if preset not in _IY_EFFECTS_PARTICLE_PRESETS:
        preset = 0
    if preset != 0:
        p = _IY_EFFECTS_PARTICLE_PRESETS[preset]
        if use_source_in_preset:
            shape_mode = 6
            blend_mode = 0
            color_start = color_end = "#ffffffff"
            emissive = 0.0
            lighting = 0.7
            velocity_stretch = 0.25 if preset in (4, 6, 9) else p["velocity_stretch"]
        else:
            shape_mode = p["shape_mode"]
            blend_mode = p["blend_mode"]
            color_start = _iy_effects_srgb_to_hex(*p["color_start"])
            color_end = _iy_effects_srgb_to_hex(*p["color_end"])
            emissive = p["emissive"]
            lighting = p["lighting"]
            velocity_stretch = p["velocity_stretch"]
        emitter_size = [v * area_scale for v in p["emitter_size"]]
        scale_start = [p["size_start_mul"]] * 3
        scale_end = [p["size_end_mul"] * p["aspect_ratio"], p["size_end_mul"], p["size_end_mul"] * p["aspect_ratio"]]
        size_base = p["size_base"] * size_scale
        emit_dir = _iy_effects_plugin_vec(*p["emit_dir"])
        gravity = _iy_effects_plugin_vec(*p["gravity"])
        config = {
            "emitter_shape": p["emitter_shape"],
            "emitter_size": emitter_size,
            "emission_mode": p["emission_mode"],
            "lifetime": max(0.05, p["lifetime"]),
            "life_random": p["life_random"],
            "burst_stagger": p["burst_stagger"],
            "cycle_time": 2.0,
            "travel_time": 120.0,
            "loop": True,
            "speed": p["speed"],
            "speed_random": p["speed_random"],
            "spread": p["spread"],
            "emit_direction": emit_dir,
            "gravity": gravity,
            "drag": p["drag"],
            "turbulence_strength": p["turbulence_strength"],
            "turbulence_freq": p["turbulence_freq"],
            "flutter_strength": p["flutter_strength"],
            "shape_mode": shape_mode,
            "orientation_mode": p["orientation_mode"],
            "size_base": size_base,
            "scale_start": scale_start,
            "scale_end": scale_end,
            "velocity_stretch": velocity_stretch,
            "rotation_speed": p["rotation_speed"],
            "fade_in": p["fade_in"],
            "fade_out": p["fade_out"],
            "twinkle": p["twinkle"],
            "blend_mode": blend_mode,
            "color_start": color_start,
            "color_end": color_end,
            "hue_variation": p["hue"],
            "sat_variation": 0.0,
            "lum_variation": 0.0,
            "emissive": emissive,
            "lighting": lighting,
            "use_source_color": p["use_source_color"],
            "prewarm": prewarm,
            "show_original": show_original,
            "burst": p["burst"],
            "source_alpha": p["source_alpha"],
            "fixed_trajectory": False,
            "calculation_mode": 0,
            "start": [0.0, 0.0, 0.0],
            "end": [0.0, 0.0, 0.0],
            "gravity_arrive_at_end": True,
            "random_pos_enabled": [False, False, False],
            "random_pos_sync": [True, True, True],
            "random_start_pos_range": [0.0, 0.0, 0.0],
            "random_end_pos_range": [0.0, 0.0, 0.0],
            "curve_range": 0.0,
            "random_scale_enabled": False,
            "random_scale_sync_se": True,
            "random_scale_sync_xyz": True,
            "random_start_scale_range": 0.0,
            "random_end_scale_range": 0.0,
            "rot_start": [0.0, 0.0, 0.0],
            "rot_end": [0.0, 0.0, 0.0],
            "random_rot_enabled": [False, False, False],
            "random_rot_sync": [True, True, True],
            "random_start_rot_range": [0.0, 0.0, 0.0],
            "random_end_rot_range": [0.0, 0.0, 0.0],
            "start_opacity": 1.0,
            "end_opacity": 1.0,
            "opacity_map": False,
            "opacity_map_mid": 1.0,
            "opacity_map_ease": 0.7,
            "random_opacity": False,
            "random_opacity_min": 0.5,
            "random_opacity_max": 1.0,
        }
    else:
        emitter_size = [
            _iy_effects_num(effect, "EmitterSizeX", 800.0, frame, 0.0) * area_scale,
            _iy_effects_num(effect, "EmitterSizeY", 500.0, frame, 0.0) * area_scale,
            _iy_effects_num(effect, "EmitterSizeZ", 400.0, frame, 0.0) * area_scale,
        ]
        emit_dir = _iy_effects_particle_emit_dir(
            _iy_effects_num(effect, "ForcePitch", -90.0, frame),
            _iy_effects_num(effect, "ForceYaw", 0.0, frame),
            _iy_effects_num(effect, "ForceRoll", 0.0, frame),
        )
        start_raw = [
            _iy_effects_num(effect, "StartX", 0.0, frame),
            _iy_effects_num(effect, "StartY", 0.0, frame),
            _iy_effects_num(effect, "StartZ", 0.0, frame),
        ]
        end_raw = [
            _iy_effects_num(effect, "EndX", 0.0, frame),
            _iy_effects_num(effect, "EndY", 300.0, frame),
            _iy_effects_num(effect, "EndZ", 0.0, frame),
        ]
        if _iy_effects_bool(effect, "SyncStartEndPosX", False, frame):
            end_raw[0] += start_raw[0]
        if _iy_effects_bool(effect, "SyncStartEndPosY", False, frame):
            end_raw[1] += start_raw[1]
        if _iy_effects_bool(effect, "SyncStartEndPosZ", False, frame):
            end_raw[2] += start_raw[2]
        rot_start_raw = [
            _iy_effects_num(effect, "RotStartX", 0.0, frame),
            _iy_effects_num(effect, "RotStartY", 0.0, frame),
            _iy_effects_num(effect, "RotStartZ", 0.0, frame),
        ]
        rot_end_raw = [
            _iy_effects_num(effect, "RotEndX", 0.0, frame),
            _iy_effects_num(effect, "RotEndY", 0.0, frame),
            _iy_effects_num(effect, "RotEndZ", 0.0, frame),
        ]
        shape_mode = _iy_effects_enum_field(effect, "ShapeMode", 6, frame, {
            "softcircle": 0, "hardcircle": 1, "star": 2, "petal": 3, "spark": 4,
            "ring": 5, "sourcetexture": 6, "quadcard": 7, "cube3d": 8, "diamond3d": 9,
        })
        orientation_mode = _iy_effects_enum_field(effect, "OrientationMode", 2, frame, {
            "billboard": 0, "velocityaligned": 1, "free3d": 2,
            "billboardy": 3, "velocityaligned2d": 4,
        })
        blend_mode = _iy_effects_enum_field(effect, "BlendMode", 0, frame, {
            "alpha": 0, "additive": 1,
        })
        color_start = _iy_effects_color(effect, "ColorStart", "#FFFFFFFF", frame)
        color_end = _iy_effects_color(effect, "ColorEnd", "#FFFFFFFF", frame)
        random_color = _iy_effects_bool(effect, "RandomColorToggle", False, frame)
        random_scale = _iy_effects_bool(effect, "RandomScaleToggle", False, frame)
        random_opacity = _iy_effects_bool(effect, "RandomOpacityToggle", False, frame)
        fixed_trajectory = _iy_effects_bool(effect, "FixedTrajectory", True, frame)
        config = {
            "emitter_shape": _iy_effects_enum_field(effect, "EmitterShape", 0, frame, {
                "box": 0, "sphere": 1, "spheresurface": 2, "ring": 3,
                "plane": 4, "point": 5, "sourceimagealpha": 6,
            }),
            "emitter_size": emitter_size,
            "emission_mode": _iy_effects_enum_field(effect, "EmissionMode", 0, frame, {
                "continuous": 0, "burst": 1, "frameinterval": 2,
            }),
            "lifetime": max(0.05, _iy_effects_num(effect, "Lifetime", 3.5, frame, 0.05)),
            "life_random": _iy_effects_num(effect, "LifeRandom", 35.0, frame, 0.0, 85.0) / 100.0,
            "burst_stagger": 0.05,
            "cycle_time": _iy_effects_num(effect, "CycleTime", 2.0, frame, 0.05),
            "travel_time": _iy_effects_num(effect, "TravelTime", 120.0, frame, 1.0),
            "loop": _iy_effects_bool(effect, "LoopToggle", True, frame),
            "speed": _iy_effects_num(effect, "Speed", 90.0, frame, 0.0),
            "speed_random": _iy_effects_num(effect, "SpeedRandom", 40.0, frame, 0.0, 100.0) / 100.0,
            "spread": _iy_effects_num(effect, "SpreadAngle", 180.0, frame, 0.0, 180.0),
            "emit_direction": emit_dir,
            "gravity": _iy_effects_plugin_vec(
                _iy_effects_num(effect, "GravityX", 0.0, frame),
                _iy_effects_num(effect, "GravityY", 60.0, frame),
                _iy_effects_num(effect, "GravityZ", 0.0, frame),
            ),
            "drag": 0.0,
            "turbulence_strength": _iy_effects_num(effect, "TurbulenceStrength", 0.0, frame, 0.0),
            "turbulence_freq": _iy_effects_num(effect, "TurbulenceFreq", 0.8, frame, 0.05, 20.0),
            "flutter_strength": _iy_effects_num(effect, "FlutterStrength", 0.0, frame, 0.0),
            "shape_mode": shape_mode,
            "orientation_mode": orientation_mode,
            "size_base": _iy_effects_num(effect, "ParticleSize", 40.0, frame, 0.5) * size_scale,
            "scale_start": [
                _iy_effects_num(effect, "ScaleStartX", 100.0, frame, 0.0) / 100.0,
                _iy_effects_num(effect, "ScaleStartY", 100.0, frame, 0.0) / 100.0,
                _iy_effects_num(effect, "ScaleStartZ", 100.0, frame, 0.0) / 100.0,
            ],
            "scale_end": [
                _iy_effects_num(effect, "ScaleEndX", 100.0, frame, 0.0) / 100.0,
                _iy_effects_num(effect, "ScaleEndY", 100.0, frame, 0.0) / 100.0,
                _iy_effects_num(effect, "ScaleEndZ", 100.0, frame, 0.0) / 100.0,
            ],
            "velocity_stretch": _iy_effects_num(effect, "VelocityStretch", 1.0, frame, 0.0),
            "rotation_speed": _iy_effects_num(effect, "RotationSpeed3D", 90.0, frame),
            "fade_in": _iy_effects_num(effect, "FadeIn", 15.0, frame, 0.0, 50.0) / 100.0,
            "fade_out": _iy_effects_num(effect, "FadeOut", 30.0, frame, 0.0, 90.0) / 100.0,
            "twinkle": _iy_effects_num(effect, "TwinkleStrength", 0.0, frame, 0.0, 100.0) / 100.0,
            "blend_mode": blend_mode,
            "color_start": color_start,
            "color_end": color_end,
            "hue_variation": (_iy_effects_num(effect, "RandomHueRange", 0.0, frame, 0.0) / 360.0 * 0.5) if random_color else 0.0,
            "sat_variation": (_iy_effects_num(effect, "RandomSatRange", 0.0, frame, 0.0) / 100.0) if random_color else 0.0,
            "lum_variation": (_iy_effects_num(effect, "RandomLumRange", 0.0, frame, 0.0) / 100.0) if random_color else 0.0,
            "emissive": _iy_effects_num(effect, "EmissiveIntensity", 0.0, frame, 0.0),
            "lighting": _iy_effects_num(effect, "LightingInfluence", 50.0, frame, 0.0, 100.0) / 100.0,
            "use_source_color": _iy_effects_bool(effect, "UseSourceColor", False, frame),
            "prewarm": prewarm,
            "show_original": show_original,
            "burst": _iy_effects_enum_field(effect, "EmissionMode", 0, frame, {
                "continuous": 0, "burst": 1, "frameinterval": 2,
            }) == 1,
            "source_alpha": False,
            "fixed_trajectory": fixed_trajectory,
            "calculation_mode": _iy_effects_enum_field(effect, "CalculationMode", 0, frame, {
                "force": 0, "endposition": 1,
            }),
            "start": _iy_effects_plugin_vec(*start_raw),
            "end": _iy_effects_plugin_vec(*end_raw),
            "gravity_arrive_at_end": _iy_effects_bool(effect, "GravityArriveAtEnd", True, frame),
            "random_pos_enabled": [
                _iy_effects_bool(effect, "RandomPosToggleX", False, frame),
                _iy_effects_bool(effect, "RandomPosToggleY", False, frame),
                _iy_effects_bool(effect, "RandomPosToggleZ", False, frame),
            ],
            "random_pos_sync": [
                _iy_effects_bool(effect, "RandomPosSyncSEX", True, frame),
                _iy_effects_bool(effect, "RandomPosSyncSEY", True, frame),
                _iy_effects_bool(effect, "RandomPosSyncSEZ", True, frame),
            ],
            "random_start_pos_range": [
                _iy_effects_num(effect, "RandomStartPosRangeX", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomStartPosRangeY", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomStartPosRangeZ", 0.0, frame, 0.0),
            ],
            "random_end_pos_range": [
                _iy_effects_num(effect, "RandomEndPosRangeX", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomEndPosRangeY", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomEndPosRangeZ", 0.0, frame, 0.0),
            ],
            "curve_range": _iy_effects_num(effect, "CurveRange", 200.0, frame, 0.0) if _iy_effects_bool(effect, "CurveToggle", False, frame) else 0.0,
            "random_scale_enabled": random_scale,
            "random_scale_sync_se": _iy_effects_bool(effect, "RandomScaleSyncSE", True, frame),
            "random_scale_sync_xyz": _iy_effects_bool(effect, "RandomScaleSyncXYZ", True, frame),
            "random_start_scale_range": _iy_effects_num(effect, "RandomStartScaleRange", 40.0, frame, 0.0) / 100.0 if random_scale else 0.0,
            "random_end_scale_range": _iy_effects_num(effect, "RandomEndScaleRange", 0.0, frame, 0.0) / 100.0 if random_scale else 0.0,
            "rot_start": _iy_effects_plugin_rot(*rot_start_raw),
            "rot_end": _iy_effects_plugin_rot(*rot_end_raw),
            "random_rot_enabled": [
                _iy_effects_bool(effect, "RandomRotToggleX", False, frame),
                _iy_effects_bool(effect, "RandomRotToggleY", False, frame),
                _iy_effects_bool(effect, "RandomRotToggleZ", False, frame),
            ],
            "random_rot_sync": [
                _iy_effects_bool(effect, "RandomRotSyncSEX", True, frame),
                _iy_effects_bool(effect, "RandomRotSyncSEY", True, frame),
                _iy_effects_bool(effect, "RandomRotSyncSEZ", True, frame),
            ],
            "random_start_rot_range": [
                _iy_effects_num(effect, "RandomStartRotRangeX", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomStartRotRangeY", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomStartRotRangeZ", 0.0, frame, 0.0),
            ],
            "random_end_rot_range": [
                _iy_effects_num(effect, "RandomEndRotRangeX", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomEndRotRangeY", 0.0, frame, 0.0),
                _iy_effects_num(effect, "RandomEndRotRangeZ", 0.0, frame, 0.0),
            ],
            "start_opacity": _iy_effects_num(effect, "StartOpacity", 100.0, frame, 0.0, 100.0) / 100.0,
            "end_opacity": _iy_effects_num(effect, "EndOpacity", 100.0, frame, 0.0, 100.0) / 100.0,
            "opacity_map": _iy_effects_bool(effect, "OpacityMapToggle", False, frame),
            "opacity_map_mid": _iy_effects_num(effect, "OpacityMapMidPoint", 100.0, frame, 0.0, 100.0) / 100.0,
            "opacity_map_ease": _iy_effects_num(effect, "OpacityMapEase", 0.7, frame, 0.0, 1.0),
            "random_opacity": random_opacity,
            "random_opacity_min": _iy_effects_num(effect, "RandomOpacityMin", 50.0, frame, 0.0, 100.0) / 100.0,
            "random_opacity_max": _iy_effects_num(effect, "RandomOpacityMax", 100.0, frame, 0.0, 100.0) / 100.0,
        }
        air = _iy_effects_num(effect, "AirResistance", 0.0, frame, 0.0, 100.0) / 100.0
        config["drag"] = (-math.log(1.0 - min(0.99, air)) * 2.0) if air > 1e-4 else 0.0

    config.update({
        "type": "iy_particles",
        "target": target,
        "count": count,
        "seed": seed,
        "time_scale": time_scale,
        "fps": float(fps),
        "affect_by_scene_wind": affect_wind,
        "cast_shadow": cast_shadow,
        "preset": preset,
    })
    _iy_effects_append(spec, config)


def _iy_effects_modifier_entry(entry, frame, spec, item, root):
    raw = entry.get("$type", entry.get("type", entry.get("Type", entry.get("ModifierType"))))
    if isinstance(raw, dict):
        raw = raw.get("$type", raw.get("type", raw.get("Name")))
    if isinstance(raw, (int, float)) and not isinstance(raw, bool):
        raw = {
            10: "Mirror", 20: "Solidify", 30: "Boolean", 40: "Array", 45: "Triangulate",
            50: "Bevel", 60: "Shrinkwrap", 70: "SubdivisionSimple",
            80: "SubdivisionCatmullClark", 85: "SimpleDeform", 90: "Displace",
        }.get(int(round(raw)), "")
    name = str(raw).split(",", 1)[0].rsplit(".", 1)[-1] if isinstance(raw, str) else ""
    key = _iy_effects_norm(name)
    kind = None
    if "simpledeform" in key:
        kind = "simple_deform"
    elif "mirror" in key:
        kind = "mirror"
    elif "solidify" in key:
        kind = "solidify"
    elif "array" in key:
        kind = "array"
    elif "bevel" in key:
        kind = "bevel"
    elif "displace" in key:
        kind = "displace"
    elif "subdivision" in key:
        kind = "subdivision"
    elif "boolean" in key:
        kind = "boolean"
    elif "shrinkwrap" in key:
        kind = "shrinkwrap"
    elif "triangulate" in key:
        kind = "triangulate"
    if kind is None:
        return None
    if not _iy_effects_bool(entry, "IsEnabled", True, frame):
        return None
    out = {"kind": kind}
    if kind == "simple_deform":
        out.update({
            "mode": _iy_effects_enum_field(entry, "Mode", 0, frame, {
                "twist": 0, "bend": 1, "taper": 2, "stretch": 3,
            }),
            "axis": _iy_effects_enum_field(entry, "Axis", 1, frame, {"x": 0, "y": 1, "z": 2}),
            "angle": _iy_effects_num(entry, "Angle", 45.0, frame),
            "factor": _iy_effects_num(entry, "Factor", 0.5, frame),
            "limit_min": _iy_effects_num(entry, "LimitMin", 0.0, frame, 0.0, 1.0),
            "limit_max": _iy_effects_num(entry, "LimitMax", 1.0, frame, 0.0, 1.0),
            "lock_x": _iy_effects_bool(entry, "LockX", False, frame),
            "lock_y": _iy_effects_bool(entry, "LockY", False, frame),
            "lock_z": _iy_effects_bool(entry, "LockZ", False, frame),
        })
    elif kind == "mirror":
        out.update({
            "mirror_x": _iy_effects_bool(entry, "MirrorX", True, frame),
            "mirror_y": _iy_effects_bool(entry, "MirrorY", False, frame),
            "mirror_z": _iy_effects_bool(entry, "MirrorZ", False, frame),
            "bisect_x": _iy_effects_bool(entry, "BisectX", False, frame),
            "bisect_y": _iy_effects_bool(entry, "BisectY", False, frame),
            "bisect_z": _iy_effects_bool(entry, "BisectZ", False, frame),
            "flip_x": _iy_effects_bool(entry, "FlipX", False, frame),
            "flip_y": _iy_effects_bool(entry, "FlipY", False, frame),
            "flip_z": _iy_effects_bool(entry, "FlipZ", False, frame),
            "merge": _iy_effects_bool(entry, "Merge", True, frame),
            "clip": _iy_effects_bool(entry, "Clip", False, frame),
            "merge_threshold": max(0.0, _iy_effects_num(entry, "MergeThreshold", 0.002, frame)),
        })
    elif kind == "solidify":
        out.update({
            "thickness": _iy_effects_num(entry, "Thickness", 0.08, frame),
            "offset": _iy_effects_num(entry, "Offset", -1.0, frame),
            "fill_rim": _iy_effects_bool(entry, "FillRim", True, frame),
            "only_rim": _iy_effects_bool(entry, "OnlyRim", False, frame),
            "even_thickness": _iy_effects_bool(entry, "EvenThickness", True, frame),
            "flip_normals": _iy_effects_bool(entry, "FlipNormals", False, frame),
            "material_offset": _iy_effects_int(entry, "MaterialOffset", 0, frame, -1000, 1000),
            "rim_material_offset": _iy_effects_int(entry, "RimMaterialOffset", 0, frame, -1000, 1000),
        })
    elif kind == "array":
        out.update({
            "count": _iy_effects_int(entry, "Count", 3, frame, 1, 200),
            "use_relative": _iy_effects_bool(entry, "UseRelativeOffset", True, frame),
            "rel": _iy_effects_plugin_vec(
                _iy_effects_num(entry, "RelX", 1.1, frame),
                _iy_effects_num(entry, "RelY", 0.0, frame),
                _iy_effects_num(entry, "RelZ", 0.0, frame),
            ),
            "use_constant": _iy_effects_bool(entry, "UseConstantOffset", False, frame),
            "const": _iy_effects_plugin_vec(
                _iy_effects_num(entry, "ConstX", 0.0, frame),
                _iy_effects_num(entry, "ConstY", 0.0, frame),
                _iy_effects_num(entry, "ConstZ", 0.0, frame),
            ),
            "rot": _iy_effects_plugin_rot(
                _iy_effects_num(entry, "RotX", 0.0, frame),
                _iy_effects_num(entry, "RotY", 0.0, frame),
                _iy_effects_num(entry, "RotZ", 0.0, frame),
            ),
            "scale": _iy_effects_num(entry, "Scale", 1.0, frame, 0.0001),
            "merge": _iy_effects_bool(entry, "Merge", False, frame),
            "merge_threshold": max(0.0, _iy_effects_num(entry, "MergeThreshold", 0.002, frame)),
        })
    elif kind == "bevel":
        out.update({
            "amount": max(0.0, _iy_effects_num(entry, "Amount", 0.08, frame)),
            "segments": _iy_effects_int(entry, "Segments", 2, frame, 1, 16),
            "angle_limit": _iy_effects_num(entry, "AngleLimitDeg", 30.0, frame, 0.0, 180.0),
            "profile": _iy_effects_num(entry, "Profile", 0.5, frame, 0.05, 1.0),
            "clamp_overlap": _iy_effects_bool(entry, "ClampOverlap", True, frame),
            "smooth": _iy_effects_bool(entry, "Smooth", True, frame),
        })
    elif kind == "displace":
        out.update({
            "texture": _iy_effects_enum_field(entry, "Texture", 0, frame, {
                "noise": 0, "voronoi": 1, "wave": 2, "checker": 3, "image": 4,
            }),
            "image": _iy_effects_path(root, iy_value(entry, "ImagePath", "", frame)),
            "direction": _iy_effects_enum_field(entry, "Direction", 0, frame, {
                "normal": 0, "x": 1, "y": 2, "z": 3,
            }),
            "coord": _iy_effects_enum_field(entry, "Coord", 0, frame, {
                "object": 0, "uv": 1,
            }),
            "strength": _iy_effects_num(entry, "Strength", 0.15, frame),
            "midlevel": _iy_effects_num(entry, "Midlevel", 0.5, frame),
            "scale": max(0.01, _iy_effects_num(entry, "Scale", 4.0, frame)),
            "detail": _iy_effects_num(entry, "Detail", 2.0, frame, 0.0, 8.0),
            "offset": _iy_effects_plugin_vec(
                _iy_effects_num(entry, "OffsetX", 0.0, frame),
                _iy_effects_num(entry, "OffsetY", 0.0, frame),
                _iy_effects_num(entry, "OffsetZ", 0.0, frame),
            ),
        })
    elif kind == "subdivision":
        out.update({
            "catmull_clark": _iy_effects_bool(entry, "CatmullClark", True, frame),
            "levels": _iy_effects_int(entry, "Levels", 1, frame, 0, 4),
            "smooth_shading": _iy_effects_bool(entry, "SmoothShading", True, frame),
            "keep_corners": _iy_effects_bool(entry, "KeepCorners", False, frame),
        })
    elif kind in ("boolean", "shrinkwrap"):
        target_source = _iy_effects_enum_field(entry, "TargetSource", 1, frame, {
            "scenelayer": 0, "builtinprimitive": 1,
        })
        target_layer = _iy_effects_int(entry, "TargetLayer", 0, frame, 0, 100)
        target_object = None
        if target_source == 0:
            items = spec.get("items") if isinstance(spec, dict) else None
            if isinstance(items, list) and 0 <= target_layer < len(items):
                candidate = items[target_layer]
                if isinstance(candidate, dict) and candidate is not item:
                    target_object = candidate.get("name")
        out.update({
            "target_source": target_source,
            "target_layer": target_layer,
            "target_object": target_object,
            "target_primitive": _iy_effects_enum_field(entry, "TargetPrimitive", 11, frame, {
                "cube": 10, "uvsphere": 11, "icosphere": 12, "circle": 13,
                "cylinder": 14, "cone": 15, "torus": 16, "beziercurve": 17, "noise3d": 18,
            }),
            "target_pos": _iy_effects_plugin_vec(
                _iy_effects_num(entry, "TargetPosX", 0.25, frame),
                _iy_effects_num(entry, "TargetPosY", 0.25, frame),
                _iy_effects_num(entry, "TargetPosZ", 0.25, frame),
            ),
            "target_rot": _iy_effects_plugin_rot(
                _iy_effects_num(entry, "TargetRotX", 0.0, frame),
                _iy_effects_num(entry, "TargetRotY", 0.0, frame),
                _iy_effects_num(entry, "TargetRotZ", 0.0, frame),
            ),
            "target_scale": [
                max(0.0001, _iy_effects_num(entry, "TargetScaleX", 0.7, frame)),
                max(0.0001, _iy_effects_num(entry, "TargetScaleY", 0.7, frame)),
                max(0.0001, _iy_effects_num(entry, "TargetScaleZ", 0.7, frame)),
            ],
        })
        if kind == "boolean":
            out["operation"] = _iy_effects_enum_field(entry, "Operation", 0, frame, {
                "difference": 0, "union": 1, "intersect": 2,
            })
        else:
            out.update({
                "mode": _iy_effects_enum_field(entry, "Mode", 0, frame, {
                    "nearestsurfacepoint": 0, "projectnormal": 1,
                    "nearestvertex": 2, "projectaxis": 3,
                }),
                "snap": _iy_effects_enum_field(entry, "Snap", 0, frame, {
                    "onsurface": 0, "outsidesurface": 1, "inside": 2, "outside": 3,
                }),
                "axis": _iy_effects_enum_field(entry, "Axis", 4, frame, {
                    "x": 0, "y": 1, "z": 2, "negx": 3, "negy": 4, "negz": 5,
                }),
                "offset": _iy_effects_num(entry, "Offset", 0.01, frame),
                "mix": _iy_effects_num(entry, "Mix", 1.0, frame, 0.0, 1.0),
            })
    elif kind == "triangulate":
        out.update({
            "quad_method": _iy_effects_enum_field(entry, "QuadMethod", 0, frame, {
                "beauty": 0, "fixed": 1, "fixedalternate": 2,
                "shortestdiagonal": 3, "longestdiagonal": 4,
            }),
            "ngon_method": _iy_effects_enum_field(entry, "NgonMethod", 0, frame, {
                "beauty": 0, "clip": 1,
            }),
            "min_vertices": _iy_effects_int(entry, "MinVertices", 4, frame, 3, 32),
            "keep_normals": _iy_effects_bool(entry, "KeepNormals", False, frame),
        })
    return out


def _iy_effects_modifiers(effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    entries = iy_value(effect, "Modifiers", [], frame)
    if entries is None:
        entries = []
    if not isinstance(entries, list):
        raise ValueError("D3DModifierVideoEffect.Modifiers must be a list")
    evaluated = []
    for entry in entries:
        if not isinstance(entry, dict):
            raise ValueError("D3DModifierVideoEffect.Modifiers entries must be objects")
        out = _iy_effects_modifier_entry(entry, frame, spec, item, root)
        if out is not None:
            evaluated.append(out)
    if evaluated:
        _iy_effects_append(spec, {"type": "iy_modifiers", "target": target, "modifiers": evaluated})


def _iy_effects_center(effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    horizontal = _iy_effects_enum_field(effect, "Horizontal", 4, frame, {
        "origin": 0, "left": 1, "center": 2, "right": 3, "custom": 4,
    })
    vertical = _iy_effects_enum_field(effect, "Vertical", 4, frame, {
        "origin": 0, "top": 1, "center": 2, "bottom": 3, "custom": 4,
    })
    depth = _iy_effects_enum_field(effect, "Depth", 4, frame, {
        "origin": 0, "front": 1, "center": 2, "back": 3, "custom": 4,
    })
    offset = _iy_effects_plugin_vec(
        _iy_effects_num(effect, "X", 0.0, frame) / 100.0,
        _iy_effects_num(effect, "Y", 0.0, frame) / 100.0,
        _iy_effects_num(effect, "Z", 0.0, frame) / 100.0,
    )
    keep = _iy_effects_bool(effect, "IsKeepPosition", False, frame)
    _iy_effects_append(spec, {
        "type": "iy_center",
        "target": target,
        "horizontal": horizontal,
        "vertical": vertical,
        "depth": depth,
        "offset": offset,
        "keep_position": keep,
    })


def _iy_effects_mesh_deform(effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    cx = _iy_effects_int(effect, "CountX", 2, frame, 2, 6)
    cy = _iy_effects_int(effect, "CountY", 2, frame, 2, 6)
    cz = _iy_effects_int(effect, "CountZ", 2, frame, 1, 6)
    interpolation = _iy_effects_enum_field(effect, "Interpolation", 1, frame, {
        "linear": 0, "catmullrom": 1, "bspline": 2,
    })
    strength = _iy_effects_num(effect, "Strength", 100.0, frame, 0.0, 200.0) * 0.01
    subdivide2d = _iy_effects_int(effect, "Subdivide2D", 24, frame, 4, 64)
    auto_subdivide3d = _iy_effects_bool(effect, "AutoSubdivide3D", True, frame)
    subdivide3d = _iy_effects_int(effect, "Subdivide3D", 0, frame, 0, 32)
    show_cage = _iy_effects_bool(effect, "ShowCageInViewport", True, frame)
    points = iy_value(effect, "Points", [], frame)
    if points is None:
        points = []
    if not isinstance(points, list):
        raise ValueError("D3DMeshDeformVideoEffect.Points must be a list")
    total = cx * cy * cz
    offsets = [[0.0, 0.0, 0.0] for _ in range(total)]
    for index, point in enumerate(points[:total]):
        if not isinstance(point, dict):
            raise ValueError("D3DMeshDeformVideoEffect.Points entries must be objects")
        offsets[index] = _iy_effects_plugin_vec(
            _iy_effects_num(point, "X", 0.0, frame),
            _iy_effects_num(point, "Y", 0.0, frame),
            _iy_effects_num(point, "Z", 0.0, frame),
        )
    _iy_effects_append(spec, {
        "type": "iy_mesh_deform",
        "target": target,
        "count_x": cx,
        "count_y": cy,
        "count_z": cz,
        "interpolation": interpolation,
        "strength": strength,
        "subdivide2d": subdivide2d,
        "auto_subdivide3d": auto_subdivide3d,
        "subdivide3d": subdivide3d,
        "show_cage": show_cage,
        "offsets": offsets,
        "is_2d": item.get("type") in ("plane", "image", "text"),
    })


def _iy_effects_outline(effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    mode = _iy_effects_enum_field(effect, "Mode", 0, frame, {
        "auto": 0, "invertedhull3d": 1, "screenspace": 2,
    })
    thickness = _iy_effects_num(effect, "Thickness", 4.0, frame, 0.0)
    world_space = _iy_effects_bool(effect, "WorldSpaceThickness", False, frame)
    color = _iy_effects_color(effect, "Color", "#FF000000", frame)
    opacity = _iy_effects_num(effect, "Opacity", 100.0, frame, 0.0, 100.0) / 100.0
    blur = _iy_effects_num(effect, "Blur", 0.0, frame, 0.0)
    quality = _iy_effects_int(effect, "Quality", 16, frame, 8, 64)
    outline_only = _iy_effects_bool(effect, "OutlineOnly", False, frame)
    depth_bias = _iy_effects_num(effect, "DepthBias", 0.0005, frame)
    smooth_normals = _iy_effects_bool(effect, "SmoothNormals", True, frame)
    _iy_effects_append(spec, {
        "type": "iy_outline",
        "target": target,
        "mode": mode,
        "thickness": thickness / 100.0,
        "world_space": world_space,
        "color": color,
        "opacity": opacity,
        "blur": blur,
        "quality": quality,
        "outline_only": outline_only,
        "depth_bias": depth_bias,
        "smooth_normals": smooth_normals,
    })


def _iy_effects_hash_seed(seed, index):
    x = (seed * 0x9E3779B9 + index * 0x85EBCA6B + 0xC2B2AE35) & 0xFFFFFFFF
    x ^= x >> 16
    x = (x * 0x7FEB352D) & 0xFFFFFFFF
    x ^= x >> 15
    x = (x * 0x846CA68B) & 0xFFFFFFFF
    x ^= x >> 16
    return x if x else 1


def _iy_effects_next01(state):
    state ^= (state << 13) & 0xFFFFFFFF
    state ^= state >> 17
    state ^= (state << 5) & 0xFFFFFFFF
    state &= 0xFFFFFFFF
    return state, (state & 0x00FFFFFF) / 16777216.0


def _iy_effects_signed(state):
    state, value = _iy_effects_next01(state)
    return state, value * 2.0 - 1.0


def _iy_effects_scale_of(item):
    scale = item.get("scale", 1.0)
    if isinstance(scale, (int, float)) and not isinstance(scale, bool):
        return [float(scale)] * 3
    if isinstance(scale, (list, tuple)) and len(scale) == 3:
        return [float(v) for v in scale]
    return [1.0, 1.0, 1.0]


def _iy_effects_rotation_of(item):
    rot = item.get("rotation", [0.0, 0.0, 0.0])
    if isinstance(rot, (list, tuple)) and len(rot) == 3:
        return [float(v) for v in rot]
    return [0.0, 0.0, 0.0]


def _iy_effects_unique_name(spec, base, suffix):
    items = spec.get("items", []) if isinstance(spec, dict) else []
    names = {it.get("name") for it in items if isinstance(it, dict)}
    name = f"{base}{suffix}"
    index = 1
    while name in names:
        name = f"{base}{suffix}_{index}"
        index += 1
    return name


def _iy_effects_adjust_keyframes(frames, offset, rot, scale):
    if not isinstance(frames, list):
        return
    for kf in frames:
        if not isinstance(kf, dict):
            continue
        if isinstance(kf.get("location"), (list, tuple)) and len(kf["location"]) == 3:
            kf["location"] = [float(kf["location"][i]) + offset[i] for i in range(3)]
        if isinstance(kf.get("rotation"), (list, tuple)) and len(kf["rotation"]) == 3:
            kf["rotation"] = [float(kf["rotation"][i]) + rot[i] for i in range(3)]
        if "scale" in kf:
            current = kf["scale"]
            if isinstance(current, (int, float)) and not isinstance(current, bool):
                kf["scale"] = float(current) * scale
            elif isinstance(current, (list, tuple)) and len(current) == 3:
                kf["scale"] = [float(current[i]) * scale for i in range(3)]


def _iy_effects_random_placement(effect, item, spec, frame, root):
    target = _iy_effects_target(item)
    count = _iy_effects_int(effect, "Count", 10, frame, 1, 200)
    distribution = _iy_effects_enum_field(effect, "Distribution", 0, frame, {
        "box": 0, "sphere": 1, "cylinder": 2, "ring": 3,
    })
    rx = _iy_effects_num(effect, "RangeX", 400.0, frame, 0.0)
    ry = _iy_effects_num(effect, "RangeY", 300.0, frame, 0.0)
    rz = _iy_effects_num(effect, "RangeZ", 400.0, frame, 0.0)
    min_scale = max(0.01, _iy_effects_num(effect, "MinScale", 100.0, frame) / 100.0)
    max_scale = max(min_scale, _iy_effects_num(effect, "MaxScale", 100.0, frame) / 100.0)
    rot_x = _iy_effects_num(effect, "RandomRotationX", 0.0, frame)
    rot_y = _iy_effects_num(effect, "RandomRotationY", 0.0, frame)
    rot_z = _iy_effects_num(effect, "RandomRotationZ", 0.0, frame)
    move_speed = _iy_effects_num(effect, "RandomMoveSpeed", 0.0, frame)
    rot_speed = _iy_effects_num(effect, "RandomRotSpeed", 0.0, frame)
    seed = int(max(0.0, _iy_effects_num(effect, "Seed", 1.0, frame))) & 0xFFFFFFFF
    include_original = _iy_effects_bool(effect, "IncludeOriginal", True, frame)
    fps = getattr(frame, "fps", None)
    if not isinstance(fps, (int, float)) or not fps or fps <= 0:
        fps = 30.0
    time_sec = float(frame) / float(fps)

    items = spec.get("items")
    if not isinstance(items, list):
        raise ValueError("spec['items'] must be a list")
    template = copy.deepcopy(item)
    base_location = item.get("location", [0.0, 0.0, 0.0])
    if isinstance(base_location, (list, tuple)) and len(base_location) == 3:
        base_location = [float(v) for v in base_location]
    else:
        base_location = [0.0, 0.0, 0.0]
    base_rotation = _iy_effects_rotation_of(item)
    base_scale = _iy_effects_scale_of(item)

    for i in range(count):
        state = _iy_effects_hash_seed(seed, i + 1)
        if distribution == 1:
            state, u = _iy_effects_signed(state)
            state, t = _iy_effects_next01(state)
            state, rv = _iy_effects_next01(state)
            theta = t * 2.0 * math.pi
            r = rv ** (1.0 / 3.0)
            sin_phi = math.sqrt(max(0.0, 1.0 - u * u))
            offset = [sin_phi * math.cos(theta) * rx * r, u * ry * r, sin_phi * math.sin(theta) * rz * r]
        elif distribution == 2:
            state, t = _iy_effects_next01(state)
            state, rv = _iy_effects_next01(state)
            state, y = _iy_effects_signed(state)
            theta = t * 2.0 * math.pi
            r = math.sqrt(rv)
            offset = [math.cos(theta) * rx * r, y * ry, math.sin(theta) * rz * r]
        elif distribution == 3:
            state, t = _iy_effects_next01(state)
            state, rv = _iy_effects_next01(state)
            state, y = _iy_effects_signed(state)
            theta = t * 2.0 * math.pi
            radial = 0.85 + 0.30 * rv
            offset = [math.cos(theta) * rx * radial, y * ry * 0.25, math.sin(theta) * rz * radial]
        else:
            state, sx = _iy_effects_signed(state)
            state, sy = _iy_effects_signed(state)
            state, sz = _iy_effects_signed(state)
            offset = [sx * rx, sy * ry, sz * rz]

        motion_state = _iy_effects_hash_seed(seed ^ 0x51A7BEEF, i + 1)
        if abs(move_speed) > 1e-4:
            motion_state, f0 = _iy_effects_next01(motion_state)
            motion_state, f1 = _iy_effects_next01(motion_state)
            motion_state, f2 = _iy_effects_next01(motion_state)
            motion_state, p0 = _iy_effects_next01(motion_state)
            motion_state, p1 = _iy_effects_next01(motion_state)
            motion_state, p2 = _iy_effects_next01(motion_state)
            fx, fy, fz = 0.6 + 0.8 * f0, 0.6 + 0.8 * f1, 0.6 + 0.8 * f2
            phx, phy, phz = p0 * 2.0 * math.pi, p1 * 2.0 * math.pi, p2 * 2.0 * math.pi
            amp = move_speed * 0.35
            offset[0] += (math.sin(time_sec * fx * 2.0 + phx) - math.sin(phx)) * amp
            offset[1] += (math.sin(time_sec * fy * 2.0 + phy) - math.sin(phy)) * amp
            offset[2] += (math.sin(time_sec * fz * 2.0 + phz) - math.sin(phz)) * amp

        state, scale_rand = _iy_effects_next01(state)
        scale_mul = min_scale + (max_scale - min_scale) * scale_rand
        state, dx = _iy_effects_signed(state)
        state, dy = _iy_effects_signed(state)
        state, dz = _iy_effects_signed(state)
        drot = [dx * rot_x * 0.5, dy * rot_y * 0.5, dz * rot_z * 0.5]
        if abs(rot_speed) > 1e-4:
            motion_state, ax = _iy_effects_signed(motion_state)
            motion_state, ay = _iy_effects_signed(motion_state)
            motion_state, az = _iy_effects_signed(motion_state)
            drot[0] += ax * rot_speed * time_sec
            drot[1] += ay * rot_speed * time_sec
            drot[2] += az * rot_speed * time_sec

        plugin_offset = [
            offset[0] / 100.0,
            -offset[1] / 100.0,
            offset[2] / 100.0,
        ]
        plugin_rot = [-drot[0], drot[1], -drot[2]]
        new_location = [base_location[j] + plugin_offset[j] for j in range(3)]
        new_rotation = [base_rotation[j] + plugin_rot[j] for j in range(3)]
        new_scale = [base_scale[j] * scale_mul for j in range(3)]
        if not include_original and i == 0:
            item["location"] = new_location
            item["rotation"] = new_rotation
            item["scale"] = new_scale
            _iy_effects_adjust_keyframes(item.get("keyframes"), plugin_offset, plugin_rot, scale_mul)
            continue
        copy_item = copy.deepcopy(template)
        copy_item["name"] = _iy_effects_unique_name(spec, target, f"__iyrand_{i + 1}")
        copy_item["location"] = new_location
        copy_item["rotation"] = new_rotation
        copy_item["scale"] = new_scale
        _iy_effects_adjust_keyframes(copy_item.get("keyframes"), plugin_offset, plugin_rot, scale_mul)
        items.append(copy_item)
    return True


def iy_effect(spec, item, effect, frame, root):
    """Apply one Iyahon D3D video effect to the named studio item.

    Returns True when the effect was recognised and applied, False when it was
    disabled or is outside this module's scope. Mutates item and spec in place.
    """
    if not isinstance(spec, dict):
        raise ValueError("spec must be an object")
    if not isinstance(item, dict):
        raise ValueError("item must be an object")
    if not isinstance(effect, dict):
        raise ValueError("effect must be an object")
    if not _iy_effects_bool(effect, "IsEnabled", True, frame):
        return False
    kind = _iy_effects_effect_kind(effect)
    if kind is None:
        return False
    root_path = Path(root) if root is not None else Path.cwd()
    if kind in ("cube", "sphere"):
        return bool(_iy_effects_cube_sphere(kind, effect, item, spec, frame, root_path))
    elif kind == "extrusion":
        _iy_effects_extrusion(effect, item, spec, frame, root_path)
    elif kind == "material":
        _iy_effects_material(effect, item, spec, frame, root_path)
    elif kind == "particles":
        _iy_effects_particles(effect, item, spec, frame, root_path)
    elif kind == "modifiers":
        _iy_effects_modifiers(effect, item, spec, frame, root_path)
    elif kind == "center":
        _iy_effects_center(effect, item, spec, frame, root_path)
    elif kind == "mesh_deform":
        _iy_effects_mesh_deform(effect, item, spec, frame, root_path)
    elif kind == "outline":
        _iy_effects_outline(effect, item, spec, frame, root_path)
    elif kind == "random_placement":
        _iy_effects_random_placement(effect, item, spec, frame, root_path)
    else:
        return False
    return True


