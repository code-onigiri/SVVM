"""SVVM Studio 3D rig: lip sync, WAV mouth animation, blinking, VMD and pose tracking."""

import bisect
import json
import math
import os
import random
import shutil
import struct
import subprocess
import sys
import wave

_STUDIO_RIG_POSE_BONES = {
    "hips": ("hips", "hip", "pelvis", "センター", "下半身"),
    "spine": ("spine", "上半身", "上半身2"),
    "chest": ("chest", "上半身2", "上半身"),
    "neck": ("neck", "首"),
    "head": ("head", "頭"),
    "left_shoulder": ("upper_arm.L", "upperarm.L", "arm.L", "左腕"),
    "left_elbow": ("forearm.L", "lower_arm.L", "elbow.L", "左ひじ"),
    "left_wrist": ("hand.L", "wrist.L", "左手首"),
    "right_shoulder": ("upper_arm.R", "upperarm.R", "arm.R", "右腕"),
    "right_elbow": ("forearm.R", "lower_arm.R", "elbow.R", "右ひじ"),
    "right_wrist": ("hand.R", "wrist.R", "右手首"),
    "left_hip": ("thigh.L", "upper_leg.L", "leg.L", "左足"),
    "left_knee": ("shin.L", "lower_leg.L", "knee.L", "左ひざ"),
    "left_ankle": ("foot.L", "ankle.L", "左足首"),
    "right_hip": ("thigh.R", "upper_leg.R", "leg.R", "右足"),
    "right_knee": ("shin.R", "lower_leg.R", "knee.R", "右ひざ"),
    "right_ankle": ("foot.R", "ankle.R", "右足首"),
}

_STUDIO_RIG_POSE_TARGET_SUFFIX = {
    "left_wrist": "hand.L",
    "right_wrist": "hand.R",
    "left_ankle": "foot.L",
    "right_ankle": "foot.R",
    "torso": "torso",
    "head": "head",
}

_STUDIO_RIG_POSE_SCRIPT = r'''
import json
import math
import sys


def main():
    video_path, model_path = sys.argv[1], sys.argv[2]
    import cv2
    import numpy as np
    import mediapipe as mp
    from mediapipe.tasks import python as mp_python
    from mediapipe.tasks.python import vision as mp_vision

    options = mp_vision.PoseLandmarkerOptions(
        base_options=mp_python.BaseOptions(model_asset_path=model_path),
        running_mode=mp_vision.RunningMode.VIDEO,
        num_poses=1,
        min_pose_detection_confidence=0.5,
        min_pose_presence_confidence=0.5,
        min_tracking_confidence=0.5,
        output_segmentation_masks=False,
    )
    landmarker = mp_vision.PoseLandmarker.create_from_options(options)
    capture = cv2.VideoCapture(video_path)
    if not capture.isOpened():
        close = getattr(landmarker, "close", None)
        if close is not None:
            close()
        raise ValueError("cannot open video: " + video_path)
    fps = float(capture.get(cv2.CAP_PROP_FPS))
    if not math.isfinite(fps) or fps <= 0.0:
        fps = 30.0
    frames = []
    index = 0
    try:
        while True:
            ok, bgr = capture.read()
            if not ok:
                break
            rgb = cv2.cvtColor(bgr, cv2.COLOR_BGR2RGB)
            if not rgb.flags["C_CONTIGUOUS"]:
                rgb = np.ascontiguousarray(rgb)
            image = mp.Image(image_format=mp.ImageFormat.SRGB, data=rgb)
            timestamp_ms = int(round(index * 1000.0 / fps))
            result = landmarker.detect_for_video(image, timestamp_ms)

            def pack(landmarks):
                out = []
                for lm in landmarks[0]:
                    visibility = getattr(lm, "visibility", None)
                    out.append([
                        float(lm.x), float(lm.y), float(lm.z),
                        1.0 if visibility is None else float(visibility),
                    ])
                return out

            if result.pose_landmarks:
                entry = {
                    "index": index,
                    "time": index / fps,
                    "landmarks": pack(result.pose_landmarks),
                }
                world = getattr(result, "pose_world_landmarks", None)
                if world:
                    entry["world_landmarks"] = pack(world)
                frames.append(entry)
            index += 1
    finally:
        capture.release()
        close = getattr(landmarker, "close", None)
        if close is not None:
            close()
    if index == 0:
        raise ValueError("video contains no decodable frames: " + video_path)
    print(json.dumps({
        "fps": fps,
        "frame_count": index,
        "video": video_path,
        "model": model_path,
        "frames": frames,
    }, separators=(",", ":")))


try:
    main()
except Exception as exc:
    print(str(exc), file=sys.stderr)
    sys.exit(1)
'''


def _studio_rig_dict(value, label):
    if not isinstance(value, dict):
        raise ValueError(f"{label} must be an object")
    return value


def _studio_rig_str(value, label):
    if not isinstance(value, str) or not value:
        raise ValueError(f"{label} must be a non-empty string")
    return value


def _studio_rig_int(value, label, minimum=None):
    if isinstance(value, bool) or not isinstance(value, int):
        raise ValueError(f"{label} must be an integer")
    if minimum is not None and value < minimum:
        raise ValueError(f"{label} must be at least {minimum}")
    return value


def _studio_rig_num(value, label, minimum=None, maximum=None):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{label} must be a number")
    value = float(value)
    if not math.isfinite(value):
        raise ValueError(f"{label} must be finite")
    if minimum is not None and value < minimum:
        raise ValueError(f"{label} must be at least {minimum}")
    if maximum is not None and value > maximum:
        raise ValueError(f"{label} must be at most {maximum}")
    return value


def _studio_rig_bool(value, label):
    if not isinstance(value, bool):
        raise ValueError(f"{label} must be true or false")
    return value


def _studio_rig_fps(scene):
    base = float(getattr(scene.render, "fps_base", 1.0) or 1.0)
    fps = float(scene.render.fps) / base
    if not math.isfinite(fps) or fps <= 0.0:
        raise ValueError("scene render fps must be positive")
    return fps


def _studio_rig_parse_speech(value):
    if value is None:
        return []
    if not isinstance(value, list):
        raise ValueError("speech must be a list")
    speech = []
    for i, item in enumerate(value):
        item = _studio_rig_dict(item, f"speech[{i}]")
        start = _studio_rig_int(item.get("start"), f"speech[{i}].start", 0)
        duration = _studio_rig_int(item.get("duration"), f"speech[{i}].duration", 1)
        character = _studio_rig_str(item.get("character"), f"speech[{i}].character")
        speech.append((start, duration, character))
    return speech


def _studio_rig_object(scene, name, label, mesh=False):
    name = _studio_rig_str(name, label)
    obj = scene.objects.get(name)
    if obj is None:
        raise ValueError(f"{label} object {name!r} not found in scene")
    if mesh and obj.type != "MESH":
        raise ValueError(f"{label} object {name!r} must be a mesh")
    return obj


def _studio_rig_shape_keys(scene, name, key_names, label):
    obj = _studio_rig_object(scene, name, label, mesh=True)
    keys = obj.data.shape_keys
    if keys is None:
        raise ValueError(f"{label} object {obj.name!r} has no shape keys")
    blocks = []
    for key_name in key_names:
        key_name = _studio_rig_str(key_name, f"{label} shape key")
        block = keys.key_blocks.get(key_name)
        if block is None:
            raise ValueError(f"{label} shape key {key_name!r} not found on {obj.name!r}")
        blocks.append(block)
    return obj, blocks


def _studio_rig_clear_once(cleared, id_data, data_path):
    marker = (id_data.as_pointer(), data_path)
    if marker in cleared:
        return
    cleared.add(marker)
    anim_data = getattr(id_data, "animation_data", None)
    action = getattr(anim_data, "action", None) if anim_data is not None else None
    if action is None:
        return
    fcurves = getattr(action, "fcurves", None)
    if fcurves is None:
        return
    for fcurve in list(fcurves):
        if fcurve.data_path == data_path:
            fcurves.remove(fcurve)



def _studio_rig_apply_lip_sync(scene, cfg, speech, cleared):
    cfg = _studio_rig_dict(cfg, "lip_sync")
    default_object = cfg.get("object")
    default_map = cfg.get("shape_keys")
    characters = cfg.get("characters")
    seed = _studio_rig_int(cfg.get("seed", 0), "lip_sync.seed")

    configs = {}
    if characters is None:
        if default_object is None or default_map is None:
            raise ValueError("lip_sync requires object and shape_keys")
        configs[None] = (default_object, default_map)
    else:
        characters = _studio_rig_dict(characters, "lip_sync.characters")
        for character, entry in characters.items():
            character = _studio_rig_str(character, "lip_sync.characters key")
            entry = _studio_rig_dict(entry, f"lip_sync.characters[{character!r}]")
            object_name = entry.get("object", default_object)
            shape_map = entry.get("shape_keys", default_map)
            if object_name is None or shape_map is None:
                raise ValueError(f"lip_sync.characters[{character!r}] requires object and shape_keys")
            configs[character] = (object_name, shape_map)

    prepared = {}
    for key, (object_name, shape_map) in configs.items():
        object_name = _studio_rig_str(object_name, "lip_sync.object")
        if isinstance(shape_map, (list, tuple)):
            shape_map = {
                _studio_rig_str(name, "lip_sync.shape_keys"): name for name in shape_map
            }
        shape_map = _studio_rig_dict(shape_map, "lip_sync.shape_keys")
        if not shape_map:
            raise ValueError("lip_sync.shape_keys must not be empty")
        labels, key_names = [], []
        for label, key_name in shape_map.items():
            labels.append(_studio_rig_str(label, "lip_sync.shape_keys label"))
            key_names.append(_studio_rig_str(key_name, "lip_sync.shape_keys value"))
        if len(set(key_names)) != len(key_names):
            raise ValueError("lip_sync.shape_keys maps a shape key more than once")
        _obj, blocks = _studio_rig_shape_keys(scene, object_name, key_names, "lip_sync")
        prepared[key] = (blocks, labels)

    intervals_by_config = {}
    for start, duration, character in speech:
        key = character if characters is not None else None
        if key in configs:
            intervals_by_config.setdefault(key, []).append((start, duration, character))

    for key, intervals in intervals_by_config.items():
        blocks, labels = prepared[key]
        count = len(labels)
        zeros = [0.0] * count
        weights = {}
        for start, duration, character in sorted(intervals):
            char_seed = seed + sum((i + 1) * ord(ch) for i, ch in enumerate(character))
            for offset in range(duration):
                frame = start + offset
                step = offset // 3
                index = (char_seed + step) % count
                envelope = min(1.0, (offset + 1) / 2.0, (duration - offset) / 2.0)
                wobble = 0.65 + 0.35 * math.sin((offset + char_seed) * 1.7)
                values = [0.0] * count
                values[index] = max(0.0, min(1.0, envelope * wobble))
                weights[frame] = values
            if start > 0:
                weights.setdefault(start - 1, zeros)
            weights.setdefault(start + duration, zeros)
        for block in blocks:
            _studio_rig_clear_once(cleared, block.id_data, block.path_from_id("value"))
        for frame in sorted(weights):
            for block, value in zip(blocks, weights[frame]):
                block.value = value
                block.keyframe_insert(data_path="value", frame=frame)


def _studio_rig_pcm_rms(raw, width):
    if not raw:
        return 0.0
    if width == 1:
        values = [b - 128 for b in raw]
        scale = 128.0
    elif width == 2:
        count = len(raw) // 2
        values = struct.unpack(f"<{count}h", raw[:count * 2])
        scale = 32768.0
    elif width == 3:
        values = []
        for i in range(0, len(raw) - 2, 3):
            value = raw[i] | (raw[i + 1] << 8) | (raw[i + 2] << 16)
            if value & 0x800000:
                value -= 0x1000000
            values.append(value)
        scale = 8388608.0
    else:
        count = len(raw) // 4
        values = struct.unpack(f"<{count}i", raw[:count * 4])
        scale = 2147483648.0
    if not values:
        return 0.0
    return math.sqrt(sum(v * v for v in values) / len(values)) / scale


def _studio_rig_wav_envelope(path, fps):
    try:
        with wave.open(path, "rb") as wav:
            if wav.getcomptype() != "NONE":
                raise ValueError("wav.path must be an uncompressed PCM WAV")
            channels = wav.getnchannels()
            width = wav.getsampwidth()
            rate = wav.getframerate()
            total = wav.getnframes()
            if channels < 1 or rate <= 0 or total <= 0:
                raise ValueError("wav.path contains no audio frames")
            if width not in (1, 2, 3, 4):
                raise ValueError("wav.path must use 8, 16, 24 or 32-bit PCM samples")
            count = max(1, int(math.ceil(total * fps / rate)))
            values = []
            for i in range(count):
                start = min(total - 1, max(0, int(round(i * rate / fps))))
                end = min(total, max(start + 1, int(round((i + 1) * rate / fps))))
                wav.setpos(start)
                values.append(_studio_rig_pcm_rms(wav.readframes(end - start), width))
            return values
    except (wave.Error, EOFError, OSError) as exc:
        raise ValueError(f"wav.path is not a readable WAV file: {path}") from exc


def _studio_rig_apply_wav(scene, cfg, speech, fps, cleared):
    cfg = _studio_rig_dict(cfg, "wav")
    path = _studio_rig_str(cfg.get("path"), "wav.path")
    if not os.path.isfile(path):
        raise ValueError(f"wav.path not found: {path}")
    object_name = _studio_rig_str(cfg.get("object"), "wav.object")
    key_names = cfg.get("shape_keys")
    if key_names is None:
        single = cfg.get("shape_key")
        key_names = [single] if single is not None else None
    elif isinstance(key_names, str):
        key_names = [key_names]
    if not isinstance(key_names, list) or not key_names:
        raise ValueError("wav.shape_keys must be a non-empty list")
    key_names = [_studio_rig_str(name, "wav.shape_keys") for name in key_names]
    if len(set(key_names)) != len(key_names):
        raise ValueError("wav.shape_keys contains a duplicate shape key")
    _obj, blocks = _studio_rig_shape_keys(scene, object_name, key_names, "wav")
    gain = _studio_rig_num(cfg.get("gain", 1.0), "wav.gain")
    if gain <= 0.0:
        raise ValueError("wav.gain must be greater than 0")
    threshold = _studio_rig_num(cfg.get("threshold", 0.02), "wav.threshold", 0.0, 0.99)
    smooth = _studio_rig_int(cfg.get("smooth", 0), "wav.smooth", 0)
    start_frame = _studio_rig_int(cfg.get("start_frame", 0), "wav.start_frame", 0)
    character = cfg.get("character")
    if character is not None:
        character = _studio_rig_str(character, "wav.character")
    gate = cfg.get("gate")
    if gate is None:
        gate = character is not None and any(c == character for _, _, c in speech)
    else:
        gate = _studio_rig_bool(gate, "wav.gate")

    amplitudes = _studio_rig_wav_envelope(path, fps)
    peak = max(amplitudes) if amplitudes else 0.0
    if peak > 1e-7:
        amplitudes = [min(1.0, (value / peak) * gain) for value in amplitudes]
    else:
        amplitudes = [0.0] * len(amplitudes)
    if smooth > 1:
        half = smooth // 2
        amplitudes = [
            sum(amplitudes[max(0, i - half):min(len(amplitudes), i + half + 1)])
            / (min(len(amplitudes), i + half + 1) - max(0, i - half))
            for i in range(len(amplitudes))
        ]
    if threshold > 0.0:
        amplitudes = [
            0.0 if value < threshold else (value - threshold) / (1.0 - threshold)
            for value in amplitudes
        ]
    amplitudes = [max(0.0, min(1.0, value)) for value in amplitudes]
    if gate:
        active = set()
        for start, duration, speaker in speech:
            if character is None or speaker == character:
                active.update(range(start, start + duration))
        amplitudes = [
            0.0 if start_frame + i not in active else value
            for i, value in enumerate(amplitudes)
        ]

    for block in blocks:
        _studio_rig_clear_once(cleared, block.id_data, block.path_from_id("value"))
    for i, value in enumerate(amplitudes):
        frame = start_frame + i
        for block in blocks:
            block.value = value
            block.keyframe_insert(data_path="value", frame=frame)
    boundary_frames = [start_frame + len(amplitudes)]
    if start_frame > 0:
        boundary_frames.append(start_frame - 1)
    for frame in boundary_frames:
        for block in blocks:
            block.value = 0.0
            block.keyframe_insert(data_path="value", frame=frame)


def _studio_rig_apply_blink(scene, cfg, fps, frame_start, frame_end, cleared):
    cfg = _studio_rig_dict(cfg, "blink")
    object_name = _studio_rig_str(cfg.get("object"), "blink.object")
    key_names = cfg.get("shape_keys")
    if key_names is None:
        single = cfg.get("shape_key")
        key_names = [single] if single is not None else None
    elif isinstance(key_names, str):
        key_names = [key_names]
    if not isinstance(key_names, list) or not key_names:
        raise ValueError("blink.shape_keys must be a non-empty list")
    key_names = [_studio_rig_str(name, "blink.shape_keys") for name in key_names]
    if len(set(key_names)) != len(key_names):
        raise ValueError("blink.shape_keys contains a duplicate shape key")
    _obj, blocks = _studio_rig_shape_keys(scene, object_name, key_names, "blink")
    interval = cfg.get("interval", [2.5, 5.5])
    if not isinstance(interval, (list, tuple)) or len(interval) != 2:
        raise ValueError("blink.interval must be a [min, max] pair in seconds")
    low = _studio_rig_num(interval[0], "blink.interval[0]", 0.0)
    high = _studio_rig_num(interval[1], "blink.interval[1]", 0.0)
    if high <= 0.0 or low > high:
        raise ValueError("blink.interval requires 0 <= min <= max and max > 0")
    duration = _studio_rig_int(cfg.get("duration", 4), "blink.duration", 1)
    amount = _studio_rig_num(cfg.get("amount", 1.0), "blink.amount", 0.0, 1.0)
    seed = _studio_rig_int(cfg.get("seed", 0), "blink.seed")
    start = _studio_rig_int(cfg.get("start_frame", frame_start), "blink.start_frame")
    end = _studio_rig_int(cfg.get("end_frame", frame_end), "blink.end_frame")
    if end < start:
        raise ValueError("blink.end_frame must be >= blink.start_frame")

    rng = random.Random(seed)
    weights = {}
    cursor = start
    while True:
        gap = max(1, int(round(rng.uniform(low, high) * fps)))
        cursor += gap
        if cursor > end:
            break
        weights.setdefault(cursor - 1, 0.0)
        weights.setdefault(cursor + duration, 0.0)
        half = max(1.0, duration / 2.0)
        for offset in range(duration):
            frame = cursor + offset
            curve = min(1.0, (offset + 1.0) / half, (duration - offset) / half)
            weights[frame] = max(0.0, min(1.0, amount * curve))
        cursor += duration

    for block in blocks:
        _studio_rig_clear_once(cleared, block.id_data, block.path_from_id("value"))
        if not weights:
            block.value = 0.0
    for frame in sorted(weights):
        for block in blocks:
            block.value = weights[frame]
            block.keyframe_insert(data_path="value", frame=frame)


def _studio_rig_apply_vmd(scene, cfg):
    import bpy

    cfg = _studio_rig_dict(cfg, "vmd")
    path = _studio_rig_str(cfg.get("path"), "vmd.path")
    if not os.path.isfile(path):
        raise ValueError(f"vmd.path not found: {path}")
    obj = _studio_rig_object(scene, cfg.get("object"), "vmd.object")
    scale = _studio_rig_num(cfg.get("scale", 0.08), "vmd.scale")
    if scale <= 0.0:
        raise ValueError("vmd.scale must be greater than 0")
    margin = _studio_rig_int(cfg.get("margin", 0), "vmd.margin", 0)
    bone_mapper = cfg.get("bone_mapper", "PMX")
    if bone_mapper not in ("PMX", "BLENDER", "RENAMED_BONES"):
        raise ValueError("vmd.bone_mapper must be PMX, BLENDER or RENAMED_BONES")
    rename_bones = _studio_rig_bool(cfg.get("rename_bones", True), "vmd.rename_bones")
    use_pose_mode = _studio_rig_bool(cfg.get("use_pose_mode", False), "vmd.use_pose_mode")
    use_nla = _studio_rig_bool(cfg.get("use_nla", False), "vmd.use_nla")
    use_mirror = _studio_rig_bool(cfg.get("use_mirror", False), "vmd.use_mirror")
    update_scene = _studio_rig_bool(cfg.get("update_scene_settings", False), "vmd.update_scene_settings")
    options = {
        "filepath": path,
        "scale": scale,
        "margin": margin,
        "bone_mapper": bone_mapper,
        "rename_bones": rename_bones,
        "use_pose_mode": use_pose_mode,
        "use_nla": use_nla,
        "use_mirror": use_mirror,
        "update_scene_settings": update_scene,
    }
    if "create_new_action" in cfg:
        options["create_new_action"] = _studio_rig_bool(
            cfg["create_new_action"], "vmd.create_new_action"
        )

    _studio_enable_mmd_tools()
    override = {
        "scene": scene,
        "active_object": obj,
        "object": obj,
        "selected_objects": [obj],
        "selected_editable_objects": [obj],
    }
    try:
        with bpy.context.temp_override(**override):
            result = bpy.ops.mmd_tools.import_vmd(**options)
    except (AttributeError, RuntimeError, TypeError) as exc:
        raise ValueError(f"VMD import via mmd_tools failed for {path}: {exc}") from exc
    if "FINISHED" not in result:
        raise ValueError(f"VMD import via mmd_tools was cancelled for {path}")


def _studio_rig_pose_landmark(value, label):
    if not isinstance(value, (list, tuple)) or len(value) < 3:
        raise ValueError(f"{label} must contain x, y, z")
    coords = []
    for raw in value[:4]:
        if isinstance(raw, bool) or not isinstance(raw, (int, float)):
            raise ValueError(f"{label} must contain numbers")
        raw = float(raw)
        if not math.isfinite(raw):
            raise ValueError(f"{label} must contain finite numbers")
        coords.append(raw)
    if len(coords) == 3:
        coords.append(1.0)
    return tuple(coords)


def _studio_rig_pose_landmarks(value, label):
    if not isinstance(value, (list, tuple)) or len(value) != 33:
        raise ValueError(f"{label} must contain 33 landmarks")
    return [_studio_rig_pose_landmark(item, f"{label}[{i}]") for i, item in enumerate(value)]


def _studio_rig_parse_pose_data(data, fallback_fps):
    data = _studio_rig_dict(data, "pose data")
    frames = data.get("frames")
    if not isinstance(frames, list) or not frames:
        raise ValueError("pose data contains no frames with landmarks")
    fps = _studio_rig_num(data.get("fps", fallback_fps), "pose data fps")
    if fps <= 0.0:
        raise ValueError("pose data fps must be positive")

    parsed = []
    all_world = True
    all_image = True
    for i, item in enumerate(frames):
        item = _studio_rig_dict(item, f"pose data frames[{i}]")
        world = item.get("world_landmarks")
        image = item.get("landmarks")
        valid_world = world is not None
        valid_image = image is not None
        if valid_world:
            try:
                world = _studio_rig_pose_landmarks(world, f"pose data frames[{i}].world_landmarks")
            except ValueError:
                valid_world = False
        if valid_image:
            try:
                image = _studio_rig_pose_landmarks(image, f"pose data frames[{i}].landmarks")
            except ValueError:
                valid_image = False
        if not valid_world and not valid_image:
            raise ValueError(f"pose data frames[{i}] has no valid 33-landmark pose")
        all_world = all_world and valid_world
        all_image = all_image and valid_image
        time = item.get("time")
        if time is None:
            index = item.get("index", i)
            index = _studio_rig_int(index, f"pose data frames[{i}].index", 0)
            time = index / fps
        else:
            time = _studio_rig_num(time, f"pose data frames[{i}].time", 0.0)
        parsed.append((time, world if valid_world else None, image if valid_image else None))

    use_world = all_world
    if not use_world and not all_image:
        raise ValueError("pose data frames must consistently provide world_landmarks or landmarks")
    parsed.sort(key=lambda item: item[0])
    times = [item[0] for item in parsed]
    landmarks = [item[1] if use_world else item[2] for item in parsed]
    return times, landmarks, "world" if use_world else "normalized"


def _studio_rig_interpolate_landmarks(times, landmarks, time):
    if time <= times[0]:
        return landmarks[0]
    if time >= times[-1]:
        return landmarks[-1]
    index = bisect.bisect_right(times, time)
    lo = index - 1
    hi = index
    t0, t1 = times[lo], times[hi]
    alpha = 0.0 if t1 <= t0 else (time - t0) / (t1 - t0)
    a, b = landmarks[lo], landmarks[hi]
    out = []
    for la, lb in zip(a, b):
        out.append((
            la[0] + (lb[0] - la[0]) * alpha,
            la[1] + (lb[1] - la[1]) * alpha,
            la[2] + (lb[2] - la[2]) * alpha,
            la[3] + (lb[3] - la[3]) * alpha,
        ))
    return out


def _studio_rig_pose_bones(armature, explicit):
    resolved = {}
    lower = {bone.name.lower(): bone.name for bone in armature.data.bones}
    explicit = explicit or {}
    for key in explicit:
        if key not in _STUDIO_RIG_POSE_BONES:
            raise ValueError(f"pose.bones has unknown key {key!r}")
    for key, candidates in _STUDIO_RIG_POSE_BONES.items():
        wanted = explicit.get(key)
        if wanted is not None:
            wanted = _studio_rig_str(wanted, f"pose.bones.{key}")
            if wanted not in armature.data.bones:
                raise ValueError(f"pose bone {wanted!r} not found on {armature.name!r}")
            resolved[key] = wanted
            continue
        for candidate in candidates:
            if candidate in armature.data.bones:
                resolved[key] = candidate
                break
            match = lower.get(candidate.lower())
            if match is not None:
                resolved[key] = match
                break
    return resolved


def _studio_rig_pose_center(landmarks, first, second):
    a, b = landmarks[first], landmarks[second]
    return (
        (a[0] + b[0]) * 0.5,
        (a[1] + b[1]) * 0.5,
        (a[2] + b[2]) * 0.5,
        min(a[3], b[3]),
    )


def _studio_rig_ensure_empty(scene, name, location, size):
    import bpy

    obj = scene.objects.get(name)
    if obj is None:
        obj = bpy.data.objects.get(name)
        if obj is None:
            obj = bpy.data.objects.new(name, None)
            scene.collection.objects.link(obj)
        elif obj.name not in scene.objects:
            scene.collection.objects.link(obj)
    if obj.type != "EMPTY":
        raise ValueError(f"pose target {name!r} exists but is not an empty")
    obj.empty_display_type = "SPHERE"
    obj.empty_display_size = size
    obj.location = location
    return obj


def _studio_rig_ik_constraint(pose_bone, target, chain_count):
    constraint = pose_bone.constraints.get("SVVM_IK")
    if constraint is not None and constraint.type != "IK":
        pose_bone.constraints.remove(constraint)
        constraint = None
    if constraint is None:
        constraint = pose_bone.constraints.new("IK")
        constraint.name = "SVVM_IK"
    constraint.target = target
    constraint.chain_count = chain_count
    constraint.use_stretch = False
    constraint.iterations = 40
    return constraint


def _studio_rig_track_constraint(pose_bone, target):
    constraint = pose_bone.constraints.get("SVVM_TRACK")
    if constraint is not None and constraint.type != "DAMPED_TRACK":
        pose_bone.constraints.remove(constraint)
        constraint = None
    if constraint is None:
        constraint = pose_bone.constraints.new("DAMPED_TRACK")
        constraint.name = "SVVM_TRACK"
    constraint.target = target
    constraint.track_axis = "TRACK_Y"
    return constraint


def _studio_rig_apply_pose(scene, cfg, fps, frame_start, frame_end, cleared):
    from mathutils import Vector

    cfg = _studio_rig_dict(cfg, "pose")
    armature = _studio_rig_object(scene, cfg.get("armature"), "pose.armature")
    if armature.type != "ARMATURE":
        raise ValueError(f"pose.armature object {armature.name!r} must be an armature")
    has_data = "data" in cfg and cfg["data"] is not None
    has_path = "path" in cfg and cfg["path"] is not None
    if has_data == has_path:
        raise ValueError("pose requires exactly one of data or path")
    if has_data:
        data = cfg["data"]
    else:
        path = _studio_rig_str(cfg["path"], "pose.path")
        if not os.path.isfile(path):
            raise ValueError(f"pose.path not found: {path}")
        try:
            with open(path, "r", encoding="utf-8") as handle:
                data = json.load(handle)
        except (OSError, json.JSONDecodeError) as exc:
            raise ValueError(f"pose.path is not readable pose JSON: {path}") from exc

    times, landmarks, space = _studio_rig_parse_pose_data(data, fps)
    start_frame = _studio_rig_int(cfg.get("start_frame", 0), "pose.start_frame", 0)
    scale_mult = _studio_rig_num(cfg.get("scale", 1.0), "pose.scale")
    if scale_mult <= 0.0:
        raise ValueError("pose.scale must be greater than 0")
    min_visibility = _studio_rig_num(cfg.get("min_visibility", 0.3), "pose.min_visibility", 0.0, 1.0)
    use_ik = _studio_rig_bool(cfg.get("use_ik", True), "pose.use_ik")
    track_torso = _studio_rig_bool(cfg.get("track_torso", True), "pose.track_torso")
    track_head = _studio_rig_bool(cfg.get("track_head", True), "pose.track_head")
    mirror = _studio_rig_bool(cfg.get("mirror", False), "pose.mirror")
    explicit_bones = cfg.get("bones")
    if explicit_bones is not None:
        explicit_bones = _studio_rig_dict(explicit_bones, "pose.bones")
    ik_targets = cfg.get("ik_targets")
    if ik_targets is not None:
        ik_targets = _studio_rig_dict(ik_targets, "pose.ik_targets")
        for key, value in ik_targets.items():
            if key not in _STUDIO_RIG_POSE_TARGET_SUFFIX:
                raise ValueError(f"pose.ik_targets has unknown key {key!r}")
            _studio_rig_str(value, f"pose.ik_targets.{key}")
    prefix = _studio_rig_str(cfg.get("ik_prefix", "SVVM_IK_"), "pose.ik_prefix")

    bones = _studio_rig_pose_bones(armature, explicit_bones)
    if not bones:
        raise ValueError("pose could not map any bones; provide pose.bones")

    def bone_head(key):
        return armature.data.bones[bones[key]].head_local.copy()

    def bone_tail(key):
        return armature.data.bones[bones[key]].tail_local.copy()

    if "left_hip" in bones and "right_hip" in bones:
        hip_rest = (bone_head("left_hip") + bone_head("right_hip")) * 0.5
    elif "hips" in bones:
        hip_rest = bone_head("hips")
    elif "spine" in bones:
        hip_rest = bone_head("spine")
    else:
        hip_rest = Vector((0.0, 0.0, 0.0))

    if "left_shoulder" in bones and "right_shoulder" in bones:
        shoulder_rest = (bone_head("left_shoulder") + bone_head("right_shoulder")) * 0.5
    elif "chest" in bones:
        shoulder_rest = bone_tail("chest")
    elif "spine" in bones:
        shoulder_rest = bone_tail("spine")
    else:
        shoulder_rest = hip_rest + Vector((0.0, 0.0, 0.3))
    torso_length = (shoulder_rest - hip_rest).length
    if torso_length < 1e-5:
        z_values = [bone.head_local.z for bone in armature.data.bones]
        z_values += [bone.tail_local.z for bone in armature.data.bones]
        height = max(z_values) - min(z_values) if z_values else 0.0
        torso_length = height * 0.28 if height > 1e-5 else 0.35

    torso_samples = []
    for pose in landmarks:
        hip_center = _studio_rig_pose_center(pose, 23, 24)
        shoulder_center = _studio_rig_pose_center(pose, 11, 12)
        torso_samples.append(math.dist(hip_center[:3], shoulder_center[:3]))
    torso_samples.sort()
    pose_torso = torso_samples[len(torso_samples) // 2]
    if pose_torso < 1e-6:
        pose_torso = 0.35 if space == "world" else 0.25
    pose_scale = torso_length / pose_torso * scale_mult

    time_origin = times[0]
    out_start = start_frame
    out_end = start_frame + int(round(max(0.0, times[-1] - time_origin) * fps))
    if frame_end >= out_start:
        out_end = min(out_end, frame_end)
    out_end = max(out_start, out_end)

    def target_name(semantic):
        if ik_targets is not None and semantic in ik_targets:
            return ik_targets[semantic]
        return prefix + _STUDIO_RIG_POSE_TARGET_SUFFIX[semantic]

    targets = []
    empty_size = max(0.02, torso_length * 0.15)

    def add_target(semantic, kind, index, indices, rest_local):
        empty = _studio_rig_ensure_empty(
            scene, target_name(semantic), armature.matrix_world @ rest_local, empty_size
        )
        target = {
            "semantic": semantic,
            "kind": kind,
            "index": index,
            "indices": indices,
            "rest": rest_local.copy(),
            "last": rest_local.copy(),
            "valid": False,
            "empty": empty,
        }
        targets.append(target)
        return target

    limb_targets = {}
    if use_ik:
        for semantic, landmark, lower_key, upper_key, end_key, fallback_key in (
            ("left_wrist", 15, "left_elbow", "left_shoulder", "left_wrist", "left_elbow"),
            ("right_wrist", 16, "right_elbow", "right_shoulder", "right_wrist", "right_elbow"),
            ("left_ankle", 27, "left_knee", "left_hip", "left_ankle", "left_knee"),
            ("right_ankle", 28, "right_knee", "right_hip", "right_ankle", "right_knee"),
        ):
            if lower_key not in bones:
                continue
            if end_key in bones:
                rest = bone_head(end_key)
            else:
                rest = bone_tail(fallback_key)
            target = add_target(semantic, "landmark", landmark, None, rest)
            limb_targets[semantic] = (target, lower_key, upper_key)

    torso_target = None
    torso_bone = bones.get("chest") or bones.get("spine")
    if track_torso and torso_bone is not None:
        torso_target = add_target("torso", "center", None, (11, 12), shoulder_rest)

    head_target = None
    head_bone = bones.get("head") or bones.get("neck")
    if track_head and head_bone is not None:
        if "head" in bones:
            head_rest = bone_tail("head")
        elif "neck" in bones:
            head_rest = bone_tail("neck")
        else:
            head_rest = shoulder_rest + Vector((0.0, 0.0, torso_length * 0.5))
        head_target = add_target("head", "head", None, (7, 8), head_rest)

    if not targets:
        raise ValueError("pose could not find armature limb, torso or head bones to drive")

    for target, elbow_key, upper_key in limb_targets.values():
        chain_count = 2 if upper_key in bones else 1
        _studio_rig_ik_constraint(armature.pose.bones[bones[elbow_key]], target["empty"], chain_count)
    if torso_target is not None:
        _studio_rig_track_constraint(armature.pose.bones[torso_bone], torso_target["empty"])
    if head_target is not None:
        _studio_rig_track_constraint(armature.pose.bones[head_bone], head_target["empty"])

    for target in targets:
        _studio_rig_clear_once(cleared, target["empty"], "location")

    for frame in range(out_start, out_end + 1):
        pose = _studio_rig_interpolate_landmarks(
            times, landmarks, time_origin + (frame - out_start) / fps
        )
        hip_center = _studio_rig_pose_center(pose, 23, 24)
        for target in targets:
            if target["kind"] == "center":
                first, second = target["indices"]
                point = _studio_rig_pose_center(pose, first, second)
            elif target["kind"] == "head":
                ears = _studio_rig_pose_center(pose, 7, 8)
                if ears[3] >= min_visibility:
                    point = ears
                else:
                    point = pose[0]
                point = (point[0], point[1] - 0.12, point[2], point[3])
            else:
                point = pose[target["index"]]
            if point[3] >= min_visibility or not target["valid"]:
                dx = point[0] - hip_center[0]
                dy = point[1] - hip_center[1]
                dz = point[2] - hip_center[2]
                if mirror:
                    dx = -dx
                local = hip_rest + Vector((dx * pose_scale, dz * pose_scale, -dy * pose_scale))
                if point[3] >= min_visibility:
                    target["last"] = local
                    target["valid"] = True
                else:
                    local = target["last"]
            else:
                local = target["last"]
            target["empty"].location = armature.matrix_world @ local
            target["empty"].keyframe_insert(data_path="location", frame=frame)


def studio_rig(scene, spec):
    """Apply lip sync, WAV mouth animation, blinking, VMD motion and pose tracking."""
    if scene is None or not hasattr(scene, "objects") or not hasattr(scene, "render"):
        raise ValueError("scene must be a bpy scene")
    spec = _studio_rig_dict(spec, "spec")
    speech = _studio_rig_parse_speech(spec.get("speech"))
    fps = _studio_rig_fps(scene)
    frame_start = _studio_rig_int(spec.get("frame_start", scene.frame_start), "frame_start")
    frame_end = _studio_rig_int(spec.get("frame_end", scene.frame_end), "frame_end")
    if frame_end < frame_start:
        raise ValueError("frame_end must be >= frame_start")

    cleared = set()
    if spec.get("lip_sync") is not None:
        _studio_rig_apply_lip_sync(scene, spec["lip_sync"], speech, cleared)
    if spec.get("wav") is not None:
        _studio_rig_apply_wav(scene, spec["wav"], speech, fps, cleared)
    if spec.get("blink") is not None:
        _studio_rig_apply_blink(scene, spec["blink"], fps, frame_start, frame_end, cleared)
    if spec.get("vmd") is not None:
        _studio_rig_apply_vmd(scene, spec["vmd"])
    if spec.get("pose") is not None:
        _studio_rig_apply_pose(scene, spec["pose"], fps, frame_start, frame_end, cleared)
    return None


def _studio_rig_pose_python():
    override = os.environ.get("SVVM_POSE_PYTHON")
    if override:
        return override
    if "bpy" in sys.modules:
        return shutil.which("python3") or sys.executable
    return sys.executable


def studio_pose(video_path, model_path):
    """Extract MediaPipe pose landmarks in an external Python process; no downloads."""
    try:
        video_path = os.fspath(video_path)
        model_path = os.fspath(model_path)
    except TypeError as exc:
        raise ValueError("video_path and model_path must be paths") from exc
    if not isinstance(video_path, str) or not os.path.isabs(video_path):
        raise ValueError("video_path must be an absolute path")
    if not isinstance(model_path, str) or not os.path.isabs(model_path):
        raise ValueError("model_path must be an absolute path")
    if not os.path.isfile(video_path):
        raise ValueError(f"video_path not found: {video_path}")
    if not os.path.isfile(model_path):
        raise ValueError(f"model_path not found: {model_path}")
    python = _studio_rig_pose_python()
    if not python:
        raise RuntimeError("no external Python interpreter found; set SVVM_POSE_PYTHON")
    try:
        proc = subprocess.run(
            [python, "-I", "-c", _STUDIO_RIG_POSE_SCRIPT, video_path, model_path],
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError as exc:
        raise RuntimeError(f"could not start external Python {python!r}: {exc}") from exc
    if proc.returncode != 0:
        message = proc.stderr.strip() or proc.stdout.strip() or "pose extraction failed"
        raise RuntimeError(message)
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise RuntimeError("external pose extraction returned invalid JSON") from exc
