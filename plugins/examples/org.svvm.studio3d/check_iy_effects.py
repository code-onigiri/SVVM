"""Standalone verification for iy_effects.py using real iyahon.py globals (no Blender)."""

import copy
import importlib.util
from pathlib import Path


def _load(name, filename):
    path = Path(__file__).resolve().parent / filename
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _anim(value, mode="なし", frames=None):
    if frames:
        return {"AnimationType": mode, "Values": [{"Frame": f, "Value": v} for f, v in zip(frames, value)]}
    if isinstance(value, (list, tuple)):
        return {"AnimationType": mode, "Values": [{"Value": v} for v in value], "Span": 0}
    return {"AnimationType": mode, "Values": [{"Value": value}], "Span": 0}


def main():
    iyahon = _load("iyahon_check", "iyahon.py")
    fx = _load("iy_effects_check", "iy_effects.py")
    fx.iy_value = iyahon.iy_value
    fx.iy_color = iyahon.iy_color

    source = {"Length": 60, "KeyFrames": {"Frames": []}}
    frame0 = iyahon._IyFrame(0, source, 30)
    frame15 = iyahon._IyFrame(15, source, 30)
    root = Path("/tmp/iy_effects_check_root")

    # Cube on an image: replace type and move image -> texture.
    item = {"name": "img", "type": "plane", "image": "art.png", "location": [0, 0, 0]}
    spec = {"items": []}
    assert fx.iy_effect(spec, item, {
        "$type": "Iyahon_D3D11Renderer_Core.D3DEffect.Effects.CubeD3DVideoEffect, Iyahon_D3D11Renderer_Core",
        "DepthScale": _anim(250.0), "LightIntensity": _anim(0.5),
    }, frame0, root) is True
    assert item["type"] == "cube" and "image" not in item
    assert Path(item["texture"]) == (root / "art.png").resolve()
    assert spec["effects"][-1]["type"] == "iy_cube" and spec["effects"][-1]["depth_scale"] == 2.5

    item = {"name": "sphere_img", "type": "plane", "image": "art.png"}
    spec = {"items": []}
    assert fx.iy_effect(spec, item, {"$type": "SphereD3DVideoEffect", "DepthScale": _anim(1.5)}, frame0, root)
    assert item["type"] == "sphere" and spec["effects"][-1]["depth_scale"] == 1.5

    # Extrusion on text and plane.
    text = {"name": "title", "type": "text", "text": "Hi"}
    spec = {"items": []}
    assert fx.iy_effect(spec, text, {
        "$type": "ExtrusionD3DVideoEffect",
        "Thickness": _anim(200.0),
        "SideType": 2, "SideColor": "#80FF0000", "AlphaThreshold": _anim(0.5),
    }, frame0, root)
    assert text["extrude"] == 1.0 and spec["effects"][-1]["thickness"] == 2.0
    assert spec["effects"][-1]["side_color"] == "#ff000080"

    scaled_text = {"name": "scaled_title", "type": "text", "text": "Hi", "scale": 0.5}
    spec_scaled = {"items": []}
    assert fx.iy_effect(spec_scaled, scaled_text, {
        "$type": "ExtrusionD3DVideoEffect", "Thickness": _anim(200.0),
    }, frame0, root)
    assert scaled_text["extrude"] == 2.0

    # Animated value sampled by real iy_value at local frame.
    anim_source = {"Length": 30, "KeyFrames": {"Frames": []}}
    anim_frame = iyahon._IyFrame(15, anim_source, 30)
    plane = {"name": "anim_plane", "type": "plane", "image": "art.png"}
    spec = {"items": []}
    assert fx.iy_effect(spec, plane, {
        "$type": "ExtrusionD3DVideoEffect",
        "Thickness": _anim([100.0, 300.0], "直線移動"),
    }, anim_frame, root)
    assert abs(spec["effects"][-1]["thickness"] - 2.0) < 1e-6

    # Material preset and path resolution.
    mat_item = {"name": "mat", "type": "cube"}
    spec = {"items": []}
    assert fx.iy_effect(spec, mat_item, {
        "$type": "D3DMaterialVideoEffect", "Preset": _anim(4),
        "NormalMapPath": "maps/n.png", "NormalStrength": _anim(2.0),
        "TintColor": "#80FFFFFF",
    }, frame0, root)
    entry = spec["effects"][-1]
    assert entry["type"] == "iy_material" and entry["metallic"] == 1.0 and entry["roughness"] == 0.18
    assert entry["normal_map"] == str((root / "maps/n.png").resolve())
    assert entry["tint"] == "#ffe59eff"
    assert mat_item["metallic"] == 1.0 and mat_item["roughness"] == 0.18

    # Modifier stack.
    mod_item = {"name": "mod", "type": "cube"}
    spec = {"items": []}
    assert fx.iy_effect(spec, mod_item, {
        "$type": "D3DModifierVideoEffect", "Modifiers": [
            {"$type": "D3DSimpleDeformModifier", "Mode": 0, "Axis": 1, "Angle": _anim(90.0), "IsEnabled": True},
            {"$type": "D3DSolidifyModifier", "Thickness": _anim(0.2), "IsEnabled": True},
            {"$type": "D3DMirrorModifier", "IsEnabled": False},
        ],
    }, frame0, root)
    mods = spec["effects"][-1]
    assert mods["type"] == "iy_modifiers" and len(mods["modifiers"]) == 2
    assert mods["modifiers"][0]["kind"] == "simple_deform" and mods["modifiers"][0]["angle"] == 90.0
    assert mods["modifiers"][1]["kind"] == "solidify" and mods["modifiers"][1]["thickness"] == 0.2

    # Center point.
    center_item = {"name": "pivot", "type": "cube"}
    spec = {"items": []}
    assert fx.iy_effect(spec, center_item, {
        "$type": "D3DCenterPointVideoEffect", "Horizontal": 1, "Vertical": 1, "Depth": 3,
        "X": _anim(100.0), "Y": _anim(50.0), "Z": _anim(25.0), "IsKeepPosition": True,
    }, frame0, root)
    center = spec["effects"][-1]
    assert center["type"] == "iy_center" and center["horizontal"] == 1 and center["depth"] == 3
    assert center["offset"] == [1.0, -0.5, 0.25] and center["keep_position"] is True

    # Mesh deform points (Y flipped into Blender plugin axes).
    deform_item = {"name": "deform", "type": "plane"}
    spec = {"items": []}
    assert fx.iy_effect(spec, deform_item, {
        "$type": "D3DMeshDeformVideoEffect", "CountX": 2, "CountY": 2, "CountZ": 1,
        "Strength": _anim(150.0), "Points": [
            {"X": _anim(10.0), "Y": _anim(20.0), "Z": _anim(30.0)},
            {"X": _anim(0.0), "Y": _anim(0.0), "Z": _anim(0.0)},
        ],
    }, frame0, root)
    deform = spec["effects"][-1]
    assert deform["type"] == "iy_mesh_deform" and deform["strength"] == 1.5
    assert deform["offsets"][0] == [10.0, -20.0, 30.0] and len(deform["offsets"]) == 4
    assert deform["is_2d"] is True

    # Outline.
    outline_item = {"name": "edge", "type": "cube"}
    spec = {"items": []}
    assert fx.iy_effect(spec, outline_item, {
        "$type": "D3DOutlineVideoEffect", "Thickness": _anim(4.0),
        "Color": "#FF112233", "Opacity": _anim(50.0), "OutlineOnly": True, "Blur": _anim(2.0),
    }, frame0, root)
    outline = spec["effects"][-1]
    assert outline["type"] == "iy_outline" and outline["thickness"] == 0.04
    assert outline["color"] == "#112233ff" and outline["opacity"] == 0.5 and outline["outline_only"]

    # Particle presets and custom sampling.
    part_item = {"name": "snow", "type": "plane"}
    spec = {"items": []}
    assert fx.iy_effect(spec, part_item, {
        "$type": "ParticleD3DVideoEffect", "Preset": _anim(1), "ParticleCount": _anim(20),
        "TimeScale": _anim(50.0), "SizeScale": _anim(200.0), "AreaScale": _anim(50.0),
        "Seed": _anim(7),
    }, frame0, root)
    particle = spec["effects"][-1]
    assert particle["type"] == "iy_particles" and particle["count"] == 20
    assert particle["emitter_shape"] == 0 and particle["emitter_size"] == [800.0, 450.0, 500.0]
    assert particle["size_base"] == 36.0 and particle["gravity"][1] == -95.0
    assert particle["emit_direction"][1] == -1.0 and particle["color_start"].startswith("#")

    custom_item = {"name": "custom_p", "type": "cube"}
    spec = {"items": []}
    assert fx.iy_effect(spec, custom_item, {
        "$type": "ParticleD3DVideoEffect", "Preset": _anim(0), "EmitterShape": 4,
        "GravityX": _anim(10.0), "GravityY": _anim(60.0), "GravityZ": _anim(-5.0),
        "ForcePitch": _anim(90.0), "ForceYaw": _anim(0.0), "ForceRoll": _anim(0.0),
        "ColorStart": "#FF00FF00",
    }, frame0, root)
    custom = spec["effects"][-1]
    assert custom["emitter_shape"] == 4 and custom["gravity"] == [10.0, -60.0, -5.0]
    assert custom["emit_direction"][1] > 0.99 and custom["color_start"] == "#00ff00ff"

    # Random placement follows iyahon.iy_scene's "item appended later" flow.
    rand_item = {"name": "r", "type": "cube", "location": [1.0, 2.0, 3.0],
                 "rotation": [0.0, 0.0, 0.0], "scale": [1.0, 1.0, 1.0]}
    spec = {"items": []}
    eff = {
        "$type": "D3DRandomPlacementVideoEffect", "Count": _anim(3), "RangeX": _anim(200.0),
        "RangeY": _anim(100.0), "RangeZ": _anim(0.0), "MinScale": _anim(50.0),
        "MaxScale": _anim(150.0), "RandomRotationZ": _anim(0.0),
        "RandomMoveSpeed": _anim(0.0), "RandomRotSpeed": _anim(0.0),
        "Seed": _anim(42), "IncludeOriginal": True,
    }
    assert fx.iy_effect(spec, rand_item, eff, frame0, root)
    assert len(spec["items"]) == 3 and rand_item not in spec["items"]
    assert len({it["name"] for it in spec["items"]}) == 3
    locations = [tuple(it["location"]) for it in spec["items"]]

    rand_item2 = copy.deepcopy(rand_item)
    spec2 = {"items": []}
    assert fx.iy_effect(spec2, rand_item2, eff, frame0, root)
    assert [tuple(it["location"]) for it in spec2["items"]] == locations

    # Frame-dependent random motion uses the real _IyFrame.fps and local frame.
    moving = dict(eff, RandomMoveSpeed=_anim(300.0), RangeX=_anim(0.0), RangeY=_anim(0.0), RangeZ=_anim(0.0))
    moving_item_a = copy.deepcopy(rand_item)
    moving_spec_a = {"items": []}
    fx.iy_effect(moving_spec_a, moving_item_a, moving, frame0, root)
    moving_item_b = copy.deepcopy(rand_item)
    moving_spec_b = {"items": []}
    fx.iy_effect(moving_spec_b, moving_item_b, moving, frame15, root)
    assert moving_spec_a["items"][0]["location"] != moving_spec_b["items"][0]["location"]

    rand_item3 = {"name": "r3", "type": "cube", "location": [0.0, 0.0, 0.0]}
    spec3 = {"items": []}
    eff_no_original = dict(eff, Count=_anim(2), IncludeOriginal=False)
    assert fx.iy_effect(spec3, rand_item3, eff_no_original, frame0, root)
    assert len(spec3["items"]) == 1 and rand_item3["location"] != [0.0, 0.0, 0.0]
    assert rand_item3 not in spec3["items"]
    assert spec3["items"][0]["name"].startswith("r3__iyrand_")

    # Item already present in spec["items"] (direct caller) does not duplicate.
    rand_item4 = {"name": "r4", "type": "cube", "location": [0.0, 0.0, 0.0]}
    spec4 = {"items": [rand_item4]}
    assert fx.iy_effect(spec4, rand_item4, dict(eff, Count=_anim(2), IncludeOriginal=True), frame0, root)
    assert len(spec4["items"]) == 3 and spec4["items"][0] is rand_item4

    text_only = {"name": "text_only", "type": "text", "text": "Hi"}
    assert fx.iy_effect({"items": []}, text_only, {"$type": "CubeD3DVideoEffect"}, frame0, root) is False
    assert text_only["type"] == "text"

    bad_preset_item = {"name": "bad_preset", "type": "cube"}
    bad_preset_spec = {"items": []}
    assert fx.iy_effect(bad_preset_spec, bad_preset_item, {
        "$type": "ParticleD3DVideoEffect", "Preset": _anim(99),
    }, frame0, root)
    assert bad_preset_spec["effects"][-1]["preset"] == 0

    assert fx.iy_effect(spec, rand_item, {"$type": "CubeD3DVideoEffect", "IsEnabled": False}, frame0, root) is False
    assert fx.iy_effect(spec, rand_item, {"$type": "UnknownEffect"}, frame0, root) is False
    print("iy_effects checks passed")


if __name__ == "__main__":
    main()
