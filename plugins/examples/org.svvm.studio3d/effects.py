import math
import os
import struct
import wave

_STUDIO_EFFECTS_KINDS = (
    "particle_scatter",
    "wind",
    "soft_body",
    "lattice",
    "audio_reactive",
)


def _studio_effects_num(value, label, minimum=None, maximum=None, exclusive_min=False):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise ValueError(f"{label} must be a finite number")
    value = float(value)
    if minimum is not None and (value <= minimum if exclusive_min else value < minimum):
        op = "greater than" if exclusive_min else "at least"
        raise ValueError(f"{label} must be {op} {minimum}")
    if maximum is not None and value > maximum:
        raise ValueError(f"{label} must be at most {maximum}")
    return value


def _studio_effects_int(value, label, minimum=None, maximum=None):
    if isinstance(value, bool) or not isinstance(value, int):
        raise ValueError(f"{label} must be an integer")
    if minimum is not None and value < minimum:
        raise ValueError(f"{label} must be at least {minimum}")
    if maximum is not None and value > maximum:
        raise ValueError(f"{label} must be at most {maximum}")
    return value


def _studio_effects_bool(value, label):
    if not isinstance(value, bool):
        raise ValueError(f"{label} must be a boolean")
    return value


def _studio_effects_vec3(value, label, nonzero=False):
    if not isinstance(value, (list, tuple)) or len(value) != 3:
        raise ValueError(f"{label} must be a list of 3 numbers")
    out = tuple(_studio_effects_num(v, f"{label}[{i}]") for i, v in enumerate(value))
    if nonzero and out == (0.0, 0.0, 0.0):
        raise ValueError(f"{label} must not be zero")
    return out


def _studio_effects_range(value, label, positive=False):
    if not isinstance(value, (list, tuple)) or len(value) != 2:
        raise ValueError(f"{label} must be a [min, max] pair")
    lo = _studio_effects_num(value[0], f"{label}[0]", minimum=0.0, exclusive_min=positive)
    hi = _studio_effects_num(value[1], f"{label}[1]", minimum=0.0, exclusive_min=positive)
    if hi < lo:
        raise ValueError(f"{label} max must be >= min")
    return lo, hi


def _studio_effects_object(scene, name, label, mesh=False):
    if not isinstance(name, str) or not name:
        raise ValueError(f"{label} object name must be a non-empty string")
    obj = scene.objects.get(name)
    if obj is None:
        raise ValueError(f"{label} object {name!r} not found in scene")
    if mesh and obj.type != "MESH":
        raise ValueError(f"{label} object {name!r} must be a mesh")
    return obj


def _studio_effects_name(spec, kind, target_name):
    name = spec.get("name", f"StudioFX_{kind}_{target_name}")
    if not isinstance(name, str) or not name:
        raise ValueError(f"{kind}.name must be a non-empty string")
    return name


def _studio_effects_math(nodes, links, operation, a=None, b=None):
    node = nodes.new("ShaderNodeMath")
    node.operation = operation
    for index, value in enumerate((a, b)):
        if value is None:
            continue
        if isinstance(value, (int, float)):
            node.inputs[index].default_value = value
        else:
            links.new(value, node.inputs[index])
    return node.outputs[0]


def _studio_effects_vmath(nodes, links, operation, a=None, b=None, output=0):
    node = nodes.new("ShaderNodeVectorMath")
    node.operation = operation
    for index, value in enumerate((a, b)):
        if value is None:
            continue
        if isinstance(value, (int, float)):
            node.inputs[index].default_value = (value, value, value)
        elif isinstance(value, (list, tuple)):
            node.inputs[index].default_value = value
        else:
            links.new(value, node.inputs[index])
    return node.outputs[output]


def _studio_effects_combine(nodes, links, x, y, z):
    node = nodes.new("ShaderNodeCombineXYZ")
    for name, value in (("X", x), ("Y", y), ("Z", z)):
        if isinstance(value, (int, float)):
            node.inputs[name].default_value = value
        else:
            links.new(value, node.inputs[name])
    return node.outputs[0]


def _studio_effects_group(name):
    import bpy

    group = bpy.data.node_groups.new(name, "GeometryNodeTree")
    group.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    group.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    nodes = group.nodes
    links = group.links
    group_in = nodes.new("NodeGroupInput")
    group_out = nodes.new("NodeGroupOutput")
    group_in.location = (-900, 0)
    group_out.location = (900, 0)
    return group, nodes, links, group_in, group_out


def _studio_effects_add_gn_modifier(obj, name, group):
    modifier = obj.modifiers.new(name=name, type="NODES")
    modifier.node_group = group
    return modifier


def _studio_effects_mesh_area(obj):
    mesh = obj.data
    mesh.calc_loop_triangles()
    verts = mesh.vertices
    area = 0.0
    for tri in mesh.loop_triangles:
        a = verts[tri.vertices[0]].co
        b = verts[tri.vertices[1]].co
        c = verts[tri.vertices[2]].co
        area += (b - a).cross(c - a).length * 0.5
    return area


def _studio_effects_particle_prototype(scene):
    import bpy

    proto = scene.objects.get("StudioFX_ParticlePrototype")
    if proto is not None:
        if proto.type != "MESH":
            raise ValueError("existing StudioFX_ParticlePrototype object must be a mesh")
        return proto

    radius = 0.1
    verts = [
        (radius, 0.0, 0.0), (-radius, 0.0, 0.0),
        (0.0, radius, 0.0), (0.0, -radius, 0.0),
        (0.0, 0.0, radius), (0.0, 0.0, -radius),
    ]
    faces = [
        (0, 2, 4), (2, 1, 4), (1, 3, 4), (3, 0, 4),
        (2, 0, 5), (1, 2, 5), (3, 1, 5), (0, 3, 5),
    ]
    mesh = bpy.data.meshes.new("StudioFX_ParticlePrototype")
    mesh.from_pydata(verts, [], faces)
    mesh.update()
    proto = bpy.data.objects.new("StudioFX_ParticlePrototype", mesh)
    scene.collection.objects.link(proto)
    proto.hide_render = True
    try:
        proto.hide_set(True)
    except RuntimeError:
        pass
    return proto


def _studio_effects_particle_scatter(scene, spec):
    target = _studio_effects_object(scene, spec.get("target"), "particle_scatter target", mesh=True)
    name = _studio_effects_name(spec, "particle_scatter", target.name)
    count = _studio_effects_int(spec.get("count", 200), "particle_scatter.count", minimum=1)
    seed = _studio_effects_int(spec.get("seed", 0), "particle_scatter.seed")
    scale_min, scale_max = _studio_effects_range(
        spec.get("scale", [0.5, 1.5]), "particle_scatter.scale", positive=True
    )
    anim = spec.get("animation", {})
    if not isinstance(anim, dict):
        raise ValueError("particle_scatter.animation must be an object")
    spin = _studio_effects_num(anim.get("spin", 1.0), "particle_scatter.animation.spin")
    bob = _studio_effects_num(anim.get("bob", 0.05), "particle_scatter.animation.bob", minimum=0.0)
    bob_speed = _studio_effects_num(
        anim.get("bob_speed", 2.0), "particle_scatter.animation.bob_speed"
    )
    drift = _studio_effects_vec3(
        anim.get("drift", [0.0, 0.0, 0.0]), "particle_scatter.animation.drift"
    )

    instance_name = spec.get("instance")
    if instance_name is None:
        proto = _studio_effects_particle_prototype(scene)
    else:
        proto = _studio_effects_object(scene, instance_name, "particle_scatter instance")

    area = _studio_effects_mesh_area(target)
    if area <= 0.0:
        raise ValueError("particle_scatter target has no faces")
    density = count / area

    group, nodes, links, group_in, group_out = _studio_effects_group(name)

    dist = nodes.new("GeometryNodeDistributePointsOnFaces")
    dist.distribute_method = "RANDOM"
    dist.location = (-650, 150)
    dist.inputs["Density"].default_value = density
    dist.inputs["Seed"].default_value = seed
    links.new(group_in.outputs[0], dist.inputs[0])

    time = nodes.new("GeometryNodeInputSceneTime")
    time.location = (-900, -150)
    seconds = time.outputs["Seconds"]

    index = nodes.new("GeometryNodeInputIndex")
    index.location = (-900, -400)
    noise_w = _studio_effects_math(
        nodes, links, "ADD", index.outputs[0], float(seed) * 13.37 + 0.25
    )
    white = nodes.new("ShaderNodeTexWhiteNoise")
    white.noise_dimensions = "1D"
    white.location = (-650, -400)
    links.new(noise_w, white.inputs["W"])
    phase = _studio_effects_math(
        nodes, links, "MULTIPLY", white.outputs["Value"], 2.0 * math.pi
    )

    set_pos = nodes.new("GeometryNodeSetPosition")
    set_pos.location = (-350, 150)
    links.new(dist.outputs["Points"], set_pos.inputs["Geometry"])
    bob_angle = _studio_effects_math(
        nodes,
        links,
        "ADD",
        _studio_effects_math(nodes, links, "MULTIPLY", seconds, bob_speed),
        phase,
    )
    bob_z = _studio_effects_math(
        nodes,
        links,
        "MULTIPLY",
        _studio_effects_math(nodes, links, "SINE", bob_angle),
        bob,
    )
    bob_vec = _studio_effects_combine(nodes, links, 0.0, 0.0, bob_z)
    time_vec = _studio_effects_combine(nodes, links, seconds, seconds, seconds)
    drift_vec = _studio_effects_vmath(nodes, links, "MULTIPLY", drift, time_vec)
    offset = _studio_effects_vmath(nodes, links, "ADD", bob_vec, drift_vec)
    links.new(offset, set_pos.inputs["Offset"])

    spin_angle = _studio_effects_math(
        nodes,
        links,
        "ADD",
        _studio_effects_math(nodes, links, "MULTIPLY", seconds, spin),
        phase,
    )
    axis_raw = _studio_effects_vmath(
        nodes, links, "SUBTRACT", white.outputs["Color"], (0.5, 0.5, 0.5)
    )
    axis = _studio_effects_vmath(nodes, links, "NORMALIZE", axis_raw)
    axis_angle = nodes.new("FunctionNodeAxisAngleToRotation")
    links.new(axis, axis_angle.inputs["Axis"])
    links.new(spin_angle, axis_angle.inputs["Angle"])

    scale_value = _studio_effects_math(
        nodes,
        links,
        "ADD",
        _studio_effects_math(
            nodes, links, "MULTIPLY", white.outputs["Value"], scale_max - scale_min
        ),
        scale_min,
    )
    scale_vec = _studio_effects_combine(
        nodes, links, scale_value, scale_value, scale_value
    )

    info = nodes.new("GeometryNodeObjectInfo")
    info.transform_space = "ORIGINAL"
    info.location = (100, -250)
    info.inputs["Object"].default_value = proto

    instances = nodes.new("GeometryNodeInstanceOnPoints")
    instances.location = (400, 100)
    links.new(set_pos.outputs["Geometry"], instances.inputs["Points"])
    links.new(info.outputs["Geometry"], instances.inputs["Instance"])
    links.new(axis_angle.outputs["Rotation"], instances.inputs["Rotation"])
    links.new(scale_vec, instances.inputs["Scale"])
    links.new(instances.outputs[0], group_out.inputs[0])

    _studio_effects_add_gn_modifier(target, name, group)


def _studio_effects_wind(scene, spec):
    target = _studio_effects_object(scene, spec.get("target"), "wind target", mesh=True)
    name = _studio_effects_name(spec, "wind", target.name)
    direction = _studio_effects_vec3(
        spec.get("direction", [1.0, 0.0, 0.0]), "wind.direction", nonzero=True
    )
    length = math.sqrt(sum(v * v for v in direction))
    direction = tuple(v / length for v in direction)
    strength = _studio_effects_num(spec.get("strength", 0.2), "wind.strength", minimum=0.0)
    speed = _studio_effects_num(spec.get("speed", 1.0), "wind.speed")
    turbulence = _studio_effects_num(
        spec.get("turbulence", 0.2), "wind.turbulence", minimum=0.0
    )
    noise_scale = _studio_effects_num(
        spec.get("scale", 2.0), "wind.scale", minimum=0.0, exclusive_min=True
    )

    group, nodes, links, group_in, group_out = _studio_effects_group(name)

    time = nodes.new("GeometryNodeInputSceneTime")
    time.location = (-900, -150)
    seconds = time.outputs["Seconds"]
    position = nodes.new("GeometryNodeInputPosition")
    position.location = (-900, 100)

    wave_vector = tuple(v * noise_scale for v in direction)
    phase = _studio_effects_vmath(
        nodes, links, "DOT_PRODUCT", position.outputs["Position"], wave_vector, output=1
    )
    angle = _studio_effects_math(
        nodes,
        links,
        "ADD",
        phase,
        _studio_effects_math(nodes, links, "MULTIPLY", seconds, speed),
    )
    sway = _studio_effects_math(
        nodes,
        links,
        "MULTIPLY",
        _studio_effects_math(nodes, links, "SINE", angle),
        strength,
    )
    sway_vec = _studio_effects_vmath(
        nodes,
        links,
        "MULTIPLY",
        direction,
        _studio_effects_combine(nodes, links, sway, sway, sway),
    )

    noise = nodes.new("ShaderNodeTexNoise")
    noise.noise_dimensions = "4D"
    noise.location = (-600, -250)
    noise.inputs["Scale"].default_value = noise_scale
    noise.inputs["Detail"].default_value = 2.0
    noise.inputs["Roughness"].default_value = 0.5
    links.new(position.outputs["Position"], noise.inputs["Vector"])
    links.new(
        _studio_effects_math(nodes, links, "MULTIPLY", seconds, speed), noise.inputs["W"]
    )
    noise_vec = _studio_effects_vmath(
        nodes,
        links,
        "MULTIPLY",
        _studio_effects_vmath(
            nodes, links, "SUBTRACT", noise.outputs["Color"], (0.5, 0.5, 0.5)
        ),
        (turbulence, turbulence, turbulence),
    )
    offset = _studio_effects_vmath(nodes, links, "ADD", sway_vec, noise_vec)

    set_pos = nodes.new("GeometryNodeSetPosition")
    set_pos.location = (150, 50)
    links.new(group_in.outputs[0], set_pos.inputs["Geometry"])
    links.new(offset, set_pos.inputs["Offset"])
    links.new(set_pos.outputs["Geometry"], group_out.inputs[0])

    _studio_effects_add_gn_modifier(target, name, group)


def _studio_effects_soft_body(scene, spec):
    target = _studio_effects_object(scene, spec.get("target"), "soft_body target", mesh=True)
    name = _studio_effects_name(spec, "soft_body", target.name)
    if len(target.data.vertices) == 0:
        raise ValueError("soft_body target mesh has no vertices")

    mass = _studio_effects_num(
        spec.get("mass", 1.0), "soft_body.mass", minimum=0.0, exclusive_min=True, maximum=50000.0
    )
    stiffness = _studio_effects_num(
        spec.get("stiffness", 0.5), "soft_body.stiffness", minimum=0.0, maximum=0.999
    )
    damping = _studio_effects_num(
        spec.get("damping", 0.5), "soft_body.damping", minimum=0.0, maximum=50.0
    )
    bend = _studio_effects_num(spec.get("bend", 0.5), "soft_body.bend", minimum=0.0, maximum=10.0)
    pull = _studio_effects_num(
        spec.get("pull", 0.5), "soft_body.pull", minimum=0.0, maximum=0.999
    )
    push = _studio_effects_num(
        spec.get("push", 0.5), "soft_body.push", minimum=0.0, maximum=0.999
    )
    use_goal = _studio_effects_bool(spec.get("use_goal", True), "soft_body.use_goal")
    goal = _studio_effects_num(spec.get("goal", 0.5), "soft_body.goal", minimum=0.0, maximum=1.0)
    use_face_collision = _studio_effects_bool(
        spec.get("use_face_collision", False), "soft_body.use_face_collision"
    )

    modifier = target.modifiers.new(name=name, type="SOFT_BODY")
    settings = modifier.settings
    settings.mass = mass
    settings.goal_spring = stiffness
    settings.damping = damping
    settings.bend = bend
    settings.pull = pull
    settings.push = push
    settings.use_goal = use_goal
    settings.goal_min = 0.0
    settings.goal_max = 1.0
    settings.goal_default = goal
    settings.use_edges = True
    settings.use_face_collision = use_face_collision
    modifier.point_cache.frame_start = scene.frame_start
    modifier.point_cache.frame_end = scene.frame_end


def _studio_effects_lattice(scene, spec):
    import bpy
    from mathutils import Vector

    target = _studio_effects_object(scene, spec.get("target"), "lattice target", mesh=True)
    name = _studio_effects_name(spec, "lattice", target.name)
    if len(target.data.vertices) == 0:
        raise ValueError("lattice target mesh has no vertices")

    segments = spec.get("segments", [2, 2, 2])
    if not isinstance(segments, (list, tuple)) or len(segments) != 3:
        raise ValueError("lattice.segments must be a list of 3 integers")
    u, v, w = (
        _studio_effects_int(segments[i], f"lattice.segments[{i}]", minimum=2, maximum=16)
        for i in range(3)
    )
    interpolation = spec.get("interpolation", "bspline")
    interp_map = {
        "bspline": "KEY_BSPLINE",
        "catmull_rom": "KEY_CATMULL_ROM",
        "linear": "KEY_LINEAR",
    }
    if interpolation not in interp_map:
        raise ValueError("lattice.interpolation must be bspline, catmull_rom, or linear")
    strength = _studio_effects_num(
        spec.get("strength", 1.0), "lattice.strength", minimum=0.0, maximum=1.0
    )
    deform = spec.get("deform", {})
    if not isinstance(deform, dict):
        raise ValueError("lattice.deform must be an object")
    twist = _studio_effects_num(deform.get("twist", 0.0), "lattice.deform.twist")
    bulge = _studio_effects_num(deform.get("bulge", 0.0), "lattice.deform.bulge")
    bend = _studio_effects_num(deform.get("bend", 0.0), "lattice.deform.bend")

    corners = [target.matrix_world @ Vector(corner) for corner in target.bound_box]
    bbox_min = Vector((min(c.x for c in corners), min(c.y for c in corners), min(c.z for c in corners)))
    bbox_max = Vector((max(c.x for c in corners), max(c.y for c in corners), max(c.z for c in corners)))
    size = Vector((
        max(bbox_max.x - bbox_min.x, 0.02),
        max(bbox_max.y - bbox_min.y, 0.02),
        max(bbox_max.z - bbox_min.z, 0.02),
    ))

    lattice = bpy.data.lattices.new(f"{name}_Lattice")
    lattice_obj = bpy.data.objects.new(f"{name}_Lattice", lattice)
    collection = target.users_collection[0] if target.users_collection else scene.collection
    collection.objects.link(lattice_obj)
    lattice.points_u = u
    lattice.points_v = v
    lattice.points_w = w
    lattice.interpolation_type_u = interp_map[interpolation]
    lattice.interpolation_type_v = interp_map[interpolation]
    lattice.interpolation_type_w = interp_map[interpolation]
    points = lattice.points
    coords = [p.co.copy() for p in points]
    cmin = Vector((min(c.x for c in coords), min(c.y for c in coords), min(c.z for c in coords)))
    cmax = Vector((max(c.x for c in coords), max(c.y for c in coords), max(c.z for c in coords)))
    span = Vector((
        max(cmax.x - cmin.x, 1e-6),
        max(cmax.y - cmin.y, 1e-6),
        max(cmax.z - cmin.z, 1e-6),
    ))
    center = Vector(((cmin.x + cmax.x) * 0.5, (cmin.y + cmax.y) * 0.5, (cmin.z + cmax.z) * 0.5))

    for point in points:
        x, y, z = point.co
        tz = (z - center.z) / span.z
        dx = x - center.x
        dy = y - center.y
        angle = twist * tz
        if angle:
            ca, sa = math.cos(angle), math.sin(angle)
            dx, dy = dx * ca - dy * sa, dx * sa + dy * ca
        factor = 1.0 + bulge * (1.0 - 4.0 * tz * tz)
        dx *= factor
        dy *= factor
        x2 = center.x + dx + bend * (4.0 * tz * tz)
        y2 = center.y + dy
        point.co_deform = (x2, y2, z)
    lattice.update_tag()

    scale = Vector((size.x / span.x, size.y / span.y, size.z / span.z))
    lattice_obj.scale = scale
    lattice_obj.location = (
        bbox_min.x - scale.x * cmin.x,
        bbox_min.y - scale.y * cmin.y,
        bbox_min.z - scale.z * cmin.z,
    )

    modifier = target.modifiers.new(name=name, type="LATTICE")
    modifier.object = lattice_obj
    modifier.strength = strength


def _studio_effects_wav_rms(raw, width, channels, start_frame, end_frame):
    frame_bytes = width * channels
    chunk = raw[start_frame * frame_bytes:end_frame * frame_bytes]
    count = len(chunk) // frame_bytes
    if count <= 0:
        return 0.0
    total = 0.0
    if width == 1:
        for byte in chunk:
            value = (byte - 128) / 128.0
            total += value * value
    elif width == 2:
        for (value,) in struct.iter_unpack("<h", chunk):
            value /= 32768.0
            total += value * value
    elif width == 3:
        for i in range(0, len(chunk), 3):
            value = chunk[i] | (chunk[i + 1] << 8) | (chunk[i + 2] << 16)
            if value & 0x800000:
                value -= 0x1000000
            value /= 8388608.0
            total += value * value
    else:
        for (value,) in struct.iter_unpack("<i", chunk):
            value /= 2147483648.0
            total += value * value
    return math.sqrt(total / (count * channels))


def _studio_effects_wav_envelope(path, fps, frame_start, frame_end, smoothing):
    try:
        with wave.open(path, "rb") as wav:
            channels = wav.getnchannels()
            width = wav.getsampwidth()
            rate = wav.getframerate()
            frame_count = wav.getnframes()
            compression = wav.getcomptype()
            if compression != "NONE":
                raise ValueError("audio_reactive.wav must be uncompressed PCM")
            raw = wav.readframes(frame_count)
    except (wave.Error, EOFError, OSError) as exc:
        raise ValueError(f"audio_reactive.wav could not be read: {exc}") from exc
    if channels < 1 or width not in (1, 2, 3, 4) or rate <= 0:
        raise ValueError("audio_reactive.wav has unsupported channel/sample format")

    count = frame_end - frame_start + 1
    rms = []
    for i in range(count):
        start = int(i * rate / fps)
        end = max(start + 1, int((i + 1) * rate / fps))
        if start >= frame_count:
            rms.append(0.0)
            continue
        rms.append(_studio_effects_wav_rms(raw, width, channels, start, min(end, frame_count)))

    peak = max(rms) if rms else 0.0
    if peak <= 0.0:
        return [0.0] * count
    envelope = []
    previous = 0.0
    for value in rms:
        value /= peak
        value = smoothing * previous + (1.0 - smoothing) * value
        previous = value
        envelope.append(value)
    return envelope


def _studio_effects_audio_reactive(scene, spec):
    target = _studio_effects_object(scene, spec.get("target"), "audio_reactive target", mesh=True)
    name = _studio_effects_name(spec, "audio_reactive", target.name)
    wav_path = spec.get("wav")
    if not isinstance(wav_path, str) or not wav_path:
        raise ValueError("audio_reactive.wav must be a non-empty path string")
    wav_path = os.path.abspath(os.path.expanduser(wav_path))
    if not os.path.isfile(wav_path):
        raise ValueError(f"audio_reactive.wav file not found: {wav_path}")
    strength = _studio_effects_num(
        spec.get("strength", 0.2), "audio_reactive.strength", minimum=0.0
    )
    smoothing = _studio_effects_num(
        spec.get("smoothing", 0.3), "audio_reactive.smoothing", minimum=0.0, maximum=0.99
    )
    frame_start = _studio_effects_int(
        spec.get("frame_start", scene.frame_start), "audio_reactive.frame_start"
    )
    frame_end = _studio_effects_int(
        spec.get("frame_end", scene.frame_end), "audio_reactive.frame_end"
    )
    if frame_end < frame_start:
        raise ValueError("audio_reactive.frame_end must be >= frame_start")
    fps_base = float(scene.render.fps_base)
    fps = float(scene.render.fps) / fps_base if fps_base > 0.0 else 0.0
    if not math.isfinite(fps) or fps <= 0.0:
        raise ValueError("scene render fps must be positive")

    envelope = _studio_effects_wav_envelope(
        wav_path, fps, frame_start, frame_end, smoothing
    )

    group, nodes, links, group_in, group_out = _studio_effects_group(name)
    normal = nodes.new("GeometryNodeInputNormal")
    normal.location = (-500, -150)
    value = nodes.new("ShaderNodeValue")
    value.label = "Audio Amplitude"
    value.location = (-650, -350)
    value.outputs[0].default_value = envelope[0]
    amplitude = _studio_effects_math(nodes, links, "MULTIPLY", value.outputs[0], strength)
    amplitude_vec = _studio_effects_combine(
        nodes, links, amplitude, amplitude, amplitude
    )
    offset = _studio_effects_vmath(
        nodes, links, "MULTIPLY", normal.outputs["Normal"], amplitude_vec
    )

    set_pos = nodes.new("GeometryNodeSetPosition")
    set_pos.location = (100, 50)
    links.new(group_in.outputs[0], set_pos.inputs["Geometry"])
    links.new(offset, set_pos.inputs["Offset"])
    links.new(set_pos.outputs["Geometry"], group_out.inputs[0])

    for i, amplitude_value in enumerate(envelope):
        frame = frame_start + i
        value.outputs[0].default_value = amplitude_value
        value.outputs[0].keyframe_insert(data_path="default_value", frame=frame)

    _studio_effects_add_gn_modifier(target, name, group)


def studio_effects(scene, spec):
    """Apply procedural, physics, lattice and audio-reactive studio effects to scene objects."""
    if not hasattr(scene, "objects"):
        raise ValueError("scene must be a bpy scene")
    if not isinstance(spec, dict):
        raise ValueError("spec must be an object")
    effects = spec.get("effects", spec if "type" in spec else None)
    if isinstance(effects, dict):
        effects = [effects]
    if not isinstance(effects, list) or not effects:
        raise ValueError("spec.effects must be a non-empty list")

    handlers = {
        "particle_scatter": _studio_effects_particle_scatter,
        "wind": _studio_effects_wind,
        "soft_body": _studio_effects_soft_body,
        "lattice": _studio_effects_lattice,
        "audio_reactive": _studio_effects_audio_reactive,
    }
    for index, effect in enumerate(effects):
        if not isinstance(effect, dict):
            raise ValueError(f"effects[{index}] must be an object")
        kind = effect.get("type")
        if kind not in handlers:
            raise ValueError(
                f"effects[{index}].type must be one of {', '.join(_STUDIO_EFFECTS_KINDS)}"
            )
        handlers[kind](scene, effect)
    return None
