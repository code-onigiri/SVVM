"""Standalone verification for iy_world.py (no Blender required)."""

import importlib.util
import math
from pathlib import Path


def _load():
    path = Path(__file__).resolve().parent / "iy_world.py"
    spec = importlib.util.spec_from_file_location("iy_world_check", path)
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


def _anim(value):
    return {"AnimationType": "なし", "Values": [{"Value": value}], "Span": 0}


def _color(value):
    if not isinstance(value, str):
        return value
    text = value.strip().lstrip("#")
    if len(text) == 8:
        return f"#{text[2:].lower()}{text[:2].lower()}"
    if len(text) == 6:
        return f"#{text.lower()}ff"
    return value


def main():
    w = _load()
    w.iy_value = _value
    w.iy_color = _color
    anim = _anim

    spec = {}
    light = {
        "$type": "Iyahon_D3D11Renderer_Core.Lighting.D3DLightShapeParameter, Iyahon_D3D11Renderer_Core",
        "LightType": anim(3),
        "LightColor": anim("#FF336699"),
        "Intensity": anim(2.0),
        "DirectionX": anim(0.0),
        "DirectionY": anim(0.0),
        "DirectionZ": anim(-1.0),
        "Range": anim(5000.0),
        "AreaWidth": anim(200.0),
        "AreaHeight": anim(100.0),
        "AreaInnerAngle": anim(55.0),
        "AreaOuterAngle": anim(70.0),
        "CastShadow": anim(True),
    }
    w.iy_world(spec, light, 0, {"location": [1, 2, 3], "rotation": [0, 0, 0]}, Path("."))
    item = spec["lights"][0]
    assert item["type"] == "area" and item["energy"] == 2000.0
    assert item["color"].lower() == "#336699ff" and item["range"] == 50.0
    assert item["location"] == [1.0, 2.0, 3.0] and item["spread"] == 70.0
    assert item["target"] == [1.0, 2.0, 2.0] and item["shadow"] is True

    camera_spec = {
        "$type": "Iyahon_D3D11Renderer_Core.CameraPath.D3DCameraPathVideoEffect, Iyahon_D3D11Renderer_Core",
        "LookAt": anim(False),
        "Keyframes": [
            {"Frame": anim(0), "X": anim(0), "Y": anim(0), "Z": anim(0),
             "RotationX": anim(0), "RotationY": anim(0), "RotationZ": anim(0),
             "Fov": anim(w._IYW_DEFAULT_FOV)},
            {"Frame": anim(30), "X": anim(200), "Y": anim(-100), "Z": anim(100),
             "RotationX": anim(10), "RotationY": anim(20), "RotationZ": anim(0),
             "Fov": anim(45.0)},
        ],
    }
    spec = {"camera": {"name": "StudioLight_Camera", "location": [0, 0, 10], "rotation": [0, 0, 0]}}
    w.iy_world(spec, camera_spec, 0, {}, Path("."))
    camera = spec["camera"]
    assert camera["location"] == [0.0, 0.0, 10.0] and len(camera["path"]) == 2
    second = camera["path"][1]
    assert second["frame"] == 30.0 and second["location"] == [2.0, 1.0, 9.0]
    assert abs(second["lens"] - 36.0 / (2.0 * math.tan(math.radians(22.5)))) < 1e-6
    assert all(abs(a - b) < 1e-6 for a, b in zip(w._iyw_camera_rotation(30.0, 0.0, 0.0), (-30.0, 0.0, 0.0)))

    dof = {
        "$type": "Iyahon_D3D11Renderer_Core.D3DEffect.Effects.D3DDepthOfFieldVideoEffect, Iyahon_D3D11Renderer_Core",
        "FocusDistance": anim(500.0), "Aperture": anim(30.0),
        "FocusRange": anim(100.0), "NearBlurScale": anim(100.0),
        "FarBlurScale": anim(100.0), "MaxBlur": anim(15.0),
        "ApertureBlades": anim(6.0), "ApertureRotation": anim(30.0),
        "AnamorphicRatio": anim(1.5),
    }
    spec = {"camera": {"location": [0, 0, 10], "rotation": [0, 0, 0]}}
    w.iy_world(spec, dof, 0, {}, Path("."))
    camera_dof = spec["camera"]["dof"]
    assert camera_dof["focus_distance"] == 5.0 and abs(camera_dof["fstop"] - 2.8) < 1e-6
    assert camera_dof["blades"] == 6 and camera_dof["rotation"] == 30.0 and camera_dof["ratio"] == 1.5

    environment = {
        "$type": "Iyahon_D3D11Renderer_Core.Lighting.D3DEnvironmentShapeParameter, Iyahon_D3D11Renderer_Core",
        "OverrideRenderEngine": anim(True), "RenderEngine": anim(1),
        "CyclesRenderSamples": anim(32), "CyclesEnableDenoise": anim(True),
        "OverrideEnvironmentMap": anim(True), "EnvironmentMapPath": "missing.hdr",
        "EnvironmentRotation": anim(90.0), "EnvironmentExposure": anim(2.0),
        "ShowSkybox": anim(True), "OverrideIblAndAmbient": anim(True),
        "IblIntensity": anim(0.5), "SkyColor": anim("#FFD6E2F3"),
        "EnableFog": anim(True), "FogMode": anim(1),
        "FogColor": anim("#FFB8CCE0"), "FogDensity": anim(25.0),
        "FogStart": anim(800.0), "FogEnd": anim(4000.0),
        "FogAnisotropy": anim(0.65), "VolumetricMaxDistance": anim(4000.0),
        "VolumetricQuality": anim(32),
    }
    spec = {}
    w.iy_world(spec, environment, 0, {}, Path("."))
    assert spec["render"]["engine"] == "cycles" and spec["render"]["samples"] == 32
    assert spec["render"]["denoise"] is True and spec["render"]["max_bounces"] == 4
    assert spec["world"]["color"].lower() == "#d6e2f3ff" and spec["world"]["strength"] == 1.0
    assert spec["world"]["rotation"] == 90.0 and spec["world"]["background"] is True
    assert spec["fog"]["enabled"] is True and spec["fog"]["density"] == 0.25
    assert spec["fog"]["size"] == 80.0 and spec["environment"]["volumetric_end"] == 40.0
    assert spec["environment"]["volumetric_start"] == 8.0
    assert spec["environment"]["volumetric_samples"] == 32

    atmosphere = {
        "$type": "Iyahon_D3D11Renderer_Core.D3DEffect.Effects.D3DAtmosphereVideoEffect, Iyahon_D3D11Renderer_Core",
        "EnableFog": anim(True), "FogDensity": anim(50.0),
        "FogColor": anim("#FF0000FF"), "FogAnisotropy": anim(0.2),
        "FogStart": anim(0.0), "FogEnd": anim(1000.0),
    }
    spec = {}
    w.iy_world(spec, atmosphere, 0, {}, Path("."))
    assert spec["fog"]["density"] == 0.5 and spec["fog"]["color"].lower() == "#0000ffff"
    assert spec["fog"]["size"] == 20.0
    print("iy_world checks passed")


if __name__ == "__main__":
    main()
