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
    "iy_cube",
    "iy_sphere",
    "iy_extrusion",
    "iy_material",
    "iy_particles",
    "iy_modifiers",
    "iy_center",
    "iy_mesh_deform",
    "iy_outline",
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


def _studio_effects_iy_color(value, default=(1.0, 1.0, 1.0, 1.0)):
    if not isinstance(value, str):
        return default
    text = value.strip().lstrip("#")
    if len(text) == 3:
        text = "".join(ch * 2 for ch in text)
    if len(text) == 6:
        text += "ff"
    if len(text) != 8:
        return default
    try:
        raw = [int(text[i:i + 2], 16) / 255.0 for i in (0, 2, 4, 6)]
    except ValueError:
        return default
    lin = tuple(
        c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
        for c in raw[:3]
    )
    return (*lin, raw[3])


def _studio_effects_iy_target(scene, name):
    return _studio_effects_object(scene, name, "iy effect target")


def _studio_effects_iy_meshes(target):
    if target.type == "MESH":
        return [target]
    meshes = [obj for obj in target.children_recursive if obj.type == "MESH"]
    if target.type in ("FONT", "CURVE", "SURFACE") and not meshes:
        return [target]
    return meshes


def _studio_effects_iy_set_input(node, names, value):
    for name in names:
        sock = node.inputs.get(name)
        if sock is not None:
            try:
                sock.default_value = value
                return True
            except (TypeError, ValueError):
                return False
    return False


def _studio_effects_iy_apply_tint(nodes, links, bsdf, tint):
    if tint[0] > 0.999 and tint[1] > 0.999 and tint[2] > 0.999:
        return
    base = bsdf.inputs.get("Base Color")
    if base is None:
        return
    if base.is_linked:
        source = base.links[0].from_socket
        mix = nodes.new("ShaderNodeMixRGB")
        mix.blend_type = "MULTIPLY"
        mix.inputs["Fac"].default_value = 1.0
        mix.inputs["Color1"].default_value = (tint[0], tint[1], tint[2], 1.0)
        links.new(source, mix.inputs["Color2"])
        links.new(mix.outputs["Color"], base)
    else:
        current = tuple(base.default_value)
        base.default_value = (
            current[0] * tint[0], current[1] * tint[1], current[2] * tint[2], current[3]
        )


def _studio_effects_iy_material_apply(mat, entry):
    import bpy

    mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    out = next((node for node in nodes if node.type == "OUTPUT_MATERIAL"), None)
    if out is None:
        out = nodes.new("ShaderNodeOutputMaterial")
    bsdf = next((node for node in nodes if node.type == "BSDF_PRINCIPLED"), None)
    if bsdf is None:
        bsdf = nodes.new("ShaderNodeBsdfPrincipled")
        links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
        tex = next((node for node in nodes if node.type == "TEX_IMAGE"), None)
        if tex is not None:
            links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
            links.new(tex.outputs["Alpha"], bsdf.inputs["Alpha"])
    tint = _studio_effects_iy_color(entry.get("tint"))
    _studio_effects_iy_apply_tint(nodes, links, bsdf, tint)
    _studio_effects_iy_set_input(bsdf, ("Metallic",), float(entry.get("metallic", 0.0)))
    _studio_effects_iy_set_input(bsdf, ("Roughness",), float(entry.get("roughness", 0.35)))
    _studio_effects_iy_set_input(bsdf, ("IOR",), float(entry.get("ior", 1.45)))
    clearcoat = float(entry.get("clearcoat", 0.0))
    _studio_effects_iy_set_input(bsdf, ("Coat Weight", "Clearcoat"), clearcoat)
    if clearcoat > 0.0:
        _studio_effects_iy_set_input(bsdf, ("Coat Roughness",), 0.03)
    _studio_effects_iy_set_input(bsdf, ("Transmission Weight", "Transmission"), float(entry.get("transmission", 0.0)))
    subsurface = float(entry.get("subsurface", 0.0))
    _studio_effects_iy_set_input(bsdf, ("Subsurface Weight", "Subsurface"), subsurface)
    if subsurface > 0.0:
        sss = _studio_effects_iy_color(entry.get("subsurface_color"))
        _studio_effects_iy_set_input(bsdf, ("Subsurface Radius",), (sss[0], sss[1], sss[2]))
        _studio_effects_iy_set_input(bsdf, ("Subsurface Scale",), 0.05)
    _studio_effects_iy_set_input(bsdf, ("Sheen Weight", "Sheen"), float(entry.get("sheen", 0.0)))
    anisotropic = float(entry.get("anisotropic", 0.0))
    _studio_effects_iy_set_input(bsdf, ("Anisotropic",), anisotropic)
    if anisotropic > 0.0:
        _studio_effects_iy_set_input(
            bsdf, ("Anisotropic Rotation",), math.radians(float(entry.get("anisotropic_rotation", 0.0)))
        )
    emissive = _studio_effects_iy_color(entry.get("emissive_color"))
    _studio_effects_iy_set_input(bsdf, ("Emission Color", "Emission"), (emissive[0], emissive[1], emissive[2], 1.0))
    _studio_effects_iy_set_input(bsdf, ("Emission Strength",), max(0.0, float(entry.get("emissive_intensity", 0.0))))
    if float(entry.get("transmission", 0.0)) > 0.01:
        if hasattr(mat, "surface_render_method"):
            mat.surface_render_method = "DITHERED"
        else:
            mat.blend_method = "HASHED"
    uv_scale = float(entry.get("uv_scale", 1.0))
    uv_socket = None
    if uv_scale != 1.0 or entry.get("normal_map") or entry.get("roughness_map"):
        coord = nodes.new("ShaderNodeTexCoord")
        mapping = nodes.new("ShaderNodeMapping")
        mapping.inputs["Scale"].default_value = (uv_scale, uv_scale, 1.0)
        links.new(coord.outputs["UV"], mapping.inputs["Vector"])
        uv_socket = mapping.outputs["Vector"]
    normal_path = entry.get("normal_map")
    if normal_path:
        try:
            image = bpy.data.images.load(normal_path, check_existing=True)
            tex = nodes.new("ShaderNodeTexImage")
            tex.image = image
            if uv_socket is not None:
                links.new(uv_socket, tex.inputs["Vector"])
            nmap = nodes.new("ShaderNodeNormalMap")
            nmap.inputs["Strength"].default_value = float(entry.get("normal_strength", 1.0))
            links.new(tex.outputs["Color"], nmap.inputs["Color"])
            links.new(nmap.outputs["Normal"], bsdf.inputs["Normal"])
        except (RuntimeError, OSError):
            pass
    rough_path = entry.get("roughness_map")
    if rough_path:
        try:
            image = bpy.data.images.load(rough_path, check_existing=True)
            tex = nodes.new("ShaderNodeTexImage")
            tex.image = image
            if uv_socket is not None:
                links.new(uv_socket, tex.inputs["Vector"])
            sep = nodes.new("ShaderNodeSeparateColor")
            links.new(tex.outputs["Color"], sep.inputs["Color"])
            links.new(sep.outputs["Green"], bsdf.inputs["Roughness"])
        except (RuntimeError, OSError):
            pass
    mat.diffuse_color = (tint[0], tint[1], tint[2], 1.0)


def _studio_effects_iy_material(scene, entry):
    import bpy

    target = _studio_effects_iy_target(scene, entry.get("target"))
    objects = _studio_effects_iy_meshes(target) or [target]
    for obj in objects:
        data = getattr(obj, "data", None)
        if data is None or not hasattr(data, "materials"):
            continue
        if len(data.materials) == 0:
            mat = bpy.data.materials.new(f"{obj.name}_mat")
            data.materials.append(mat)
        for index in range(len(data.materials)):
            mat = data.materials[index]
            if mat is None:
                continue
            if mat.users > 1:
                mat = mat.copy()
                data.materials[index] = mat
            _studio_effects_iy_material_apply(mat, entry)
        if hasattr(obj, "is_shadow_catcher"):
            obj.is_shadow_catcher = bool(entry.get("shadow_catcher"))


def _studio_effects_iy_cube(scene, entry):
    target = _studio_effects_iy_target(scene, entry.get("target"))
    depth = float(entry.get("depth_scale", 1.0))
    if target.type == "MESH" and depth > 0.0:
        target.scale.z *= depth


def _studio_effects_iy_extrusion(scene, entry):
    import bpy

    target = _studio_effects_iy_target(scene, entry.get("target"))
    thickness = max(0.0, float(entry.get("thickness", 1.0)))
    side_type = entry.get("side_type", 1)
    side_color = _studio_effects_iy_color(entry.get("side_color"))
    threshold = float(entry.get("alpha_threshold", 0.99))
    for obj in _studio_effects_iy_meshes(target) or [target]:
        if obj.type in ("FONT", "CURVE", "SURFACE"):
            continue
        if obj.type != "MESH":
            continue
        mod = obj.modifiers.new(name="IY Extrusion", type="SOLIDIFY")
        mod.thickness = thickness
        mod.offset = 0.0
        mod.use_rim = True
        mod.use_rim_only = False
        if side_type == 2:
            mat = bpy.data.materials.new(f"{obj.name}_iy_side")
            mat.use_nodes = True
            bsdf = next((n for n in mat.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
            if bsdf is not None:
                bsdf.inputs["Base Color"].default_value = side_color
                bsdf.inputs["Roughness"].default_value = 0.5
            rim_index = len(obj.data.materials)
            obj.data.materials.append(mat)
            mod.material_offset = 0
            mod.material_offset_rim = rim_index
        for mat in obj.data.materials:
            if mat is None or not mat.use_nodes:
                continue
            bsdf = next((n for n in mat.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
            if bsdf is None:
                continue
            alpha = bsdf.inputs.get("Alpha")
            if alpha is None or not alpha.is_linked:
                continue
            source = alpha.links[0].from_socket
            gate = mat.node_tree.nodes.new("ShaderNodeMath")
            gate.operation = "GREATER_THAN"
            gate.inputs[1].default_value = threshold
            mat.node_tree.links.new(source, gate.inputs[0])
            mat.node_tree.links.new(gate.outputs[0], alpha)


def _studio_effects_iy_outline(scene, entry):
    import bpy

    target = _studio_effects_iy_target(scene, entry.get("target"))
    color = _studio_effects_iy_color(entry.get("color"))
    opacity = float(entry.get("opacity", 1.0))
    outline_only = bool(entry.get("outline_only", False))
    thickness = max(0.0, float(entry.get("thickness", 0.04)))
    for obj in _studio_effects_iy_meshes(target) or [target]:
        if obj.type not in ("MESH", "FONT", "CURVE", "SURFACE"):
            continue
        data = getattr(obj, "data", None)
        if data is None or not hasattr(data, "materials"):
            continue
        mat = bpy.data.materials.new(f"{obj.name}_iy_outline")
        mat.use_nodes = True
        nodes, links = mat.node_tree.nodes, mat.node_tree.links
        out = next((n for n in nodes if n.type == "OUTPUT_MATERIAL"), None)
        if out is None:
            out = nodes.new("ShaderNodeOutputMaterial")
        bsdf = next((n for n in nodes if n.type == "BSDF_PRINCIPLED"), None)
        if bsdf is not None:
            bsdf.inputs["Base Color"].default_value = (color[0], color[1], color[2], 1.0)
            bsdf.inputs["Roughness"].default_value = 1.0
            _studio_effects_iy_set_input(bsdf, ("Emission Color", "Emission"), (color[0], color[1], color[2], 1.0))
            _studio_effects_iy_set_input(bsdf, ("Emission Strength",), 1.0)
            if opacity < 0.999:
                bsdf.inputs["Alpha"].default_value = opacity
        mat.use_backface_culling = True
        if opacity < 0.999:
            if hasattr(mat, "surface_render_method"):
                mat.surface_render_method = "BLENDED"
            else:
                mat.blend_method = "BLEND"
        old_count = len(data.materials)
        outline_index = old_count
        data.materials.append(mat)
        try:
            mod = obj.modifiers.new(name="IY Outline", type="SOLIDIFY")
        except (TypeError, RuntimeError):
            data.materials.pop(index=outline_index)
            continue
        mod.thickness = thickness
        mod.offset = 1.0
        mod.use_flip_normals = True
        mod.use_rim = False
        mod.use_even_offset = True
        if hasattr(mod, "use_quality_normals"):
            mod.use_quality_normals = bool(entry.get("smooth_normals", True))
        mod.material_offset = outline_index
        if outline_only and old_count:
            clear = bpy.data.materials.new(f"{obj.name}_iy_transparent")
            clear.use_nodes = True
            nodes_c, links_c = clear.node_tree.nodes, clear.node_tree.links
            nodes_c.clear()
            out_c = nodes_c.new("ShaderNodeOutputMaterial")
            transp = nodes_c.new("ShaderNodeBsdfTransparent")
            links_c.new(transp.outputs["BSDF"], out_c.inputs["Surface"])
            for index in range(old_count):
                data.materials[index] = clear


def _studio_effects_iy_center(scene, entry):
    import bpy
    from mathutils import Matrix, Vector

    target = _studio_effects_iy_target(scene, entry.get("target"))

    def local_bounds(obj):
        if obj.type == "EMPTY":
            inv = obj.matrix_world.inverted()
            points = []
            for child in obj.children_recursive:
                if child.type in ("MESH", "FONT", "CURVE", "SURFACE", "META"):
                    for corner in child.bound_box:
                        points.append(inv @ (child.matrix_world @ Vector(corner)))
            if not points:
                return Vector((0.0, 0.0, 0.0)), Vector((0.0, 0.0, 0.0))
            lo = Vector((min(p.x for p in points), min(p.y for p in points), min(p.z for p in points)))
            hi = Vector((max(p.x for p in points), max(p.y for p in points), max(p.z for p in points)))
            return lo, hi
        corners = [Vector(corner) for corner in obj.bound_box]
        lo = Vector((min(c.x for c in corners), min(c.y for c in corners), min(c.z for c in corners)))
        hi = Vector((max(c.x for c in corners), max(c.y for c in corners), max(c.z for c in corners)))
        return lo, hi

    lo, hi = local_bounds(target)
    def axis_value(align, low, high):
        if align == 1:
            return low
        if align == 2:
            return (low + high) * 0.5
        if align == 3:
            return high
        return 0.0

    horizontal = int(entry.get("horizontal", 4))
    vertical = int(entry.get("vertical", 4))
    depth = int(entry.get("depth", 4))
    px = 0.0 if horizontal == 4 else axis_value(horizontal, lo.x, hi.x)
    if vertical == 1:
        py = hi.y
    elif vertical == 2:
        py = (lo.y + hi.y) * 0.5
    elif vertical == 3:
        py = lo.y
    else:
        py = 0.0
    if depth == 1:
        pz = hi.z
    elif depth == 2:
        pz = (lo.z + hi.z) * 0.5
    elif depth == 3:
        pz = lo.z
    else:
        pz = 0.0
    offset = entry.get("offset", [0.0, 0.0, 0.0])
    pivot = Vector((px + offset[0], py + offset[1], pz + offset[2]))
    keep = bool(entry.get("keep_position", False))
    if target.type == "EMPTY":
        for child in list(target.children):
            child.location = child.location - pivot
        if keep:
            target.location += target.matrix_world.to_3x3() @ pivot
        return
    if target.type in ("MESH", "FONT", "CURVE", "SURFACE", "META"):
        try:
            target.data.transform(Matrix.Translation(-pivot))
        except (AttributeError, TypeError, RuntimeError):
            return
        if keep:
            target.location += target.matrix_world.to_3x3() @ pivot


def _studio_effects_iy_mesh_deform(scene, entry):
    import bpy
    from mathutils import Vector

    target = _studio_effects_iy_target(scene, entry.get("target"))
    meshes = _studio_effects_iy_meshes(target) or [target]
    points_world = []
    if target.type == "MESH":
        points_world = [target.matrix_world @ Vector(corner) for corner in target.bound_box]
    else:
        for obj in meshes:
            if obj.type == "MESH":
                points_world.extend(obj.matrix_world @ Vector(corner) for corner in obj.bound_box)
    if not points_world:
        return
    bbox_min = Vector((min(p.x for p in points_world), min(p.y for p in points_world), min(p.z for p in points_world)))
    bbox_max = Vector((max(p.x for p in points_world), max(p.y for p in points_world), max(p.z for p in points_world)))
    size = Vector((max(bbox_max.x - bbox_min.x, 0.02), max(bbox_max.y - bbox_min.y, 0.02), max(bbox_max.z - bbox_min.z, 0.02)))
    cx = int(entry.get("count_x", 2))
    cy = int(entry.get("count_y", 2))
    cz = int(entry.get("count_z", 2))
    interp = {0: "KEY_LINEAR", 1: "KEY_CATMULL_ROM", 2: "KEY_BSPLINE"}.get(int(entry.get("interpolation", 1)), "KEY_CATMULL_ROM")
    lattice = bpy.data.lattices.new(f"{target.name}_IYDeform")
    lattice_obj = bpy.data.objects.new(f"{target.name}_IYDeform", lattice)
    collection = target.users_collection[0] if target.users_collection else scene.collection
    collection.objects.link(lattice_obj)
    lattice.points_u = cx
    lattice.points_v = cy
    lattice.points_w = cz
    lattice.interpolation_type_u = interp
    lattice.interpolation_type_v = interp
    lattice.interpolation_type_w = interp
    coords = [p.co.copy() for p in lattice.points]
    cmin = Vector((min(c.x for c in coords), min(c.y for c in coords), min(c.z for c in coords)))
    cmax = Vector((max(c.x for c in coords), max(c.y for c in coords), max(c.z for c in coords)))
    span = Vector((max(cmax.x - cmin.x, 1e-6), max(cmax.y - cmin.y, 1e-6), max(cmax.z - cmin.z, 1e-6)))
    offsets = entry.get("offsets") or []
    strength = float(entry.get("strength", 1.0))
    for index, point in enumerate(lattice.points):
        base = point.co
        offset = offsets[index] if index < len(offsets) else (0.0, 0.0, 0.0)
        frac = [float(offset[j]) * 0.01 * strength for j in range(3)]
        point.co_deform = (
            base.x + frac[0] * span.x,
            base.y + frac[1] * span.y,
            base.z + frac[2] * span.z,
        )
    lattice.update_tag()
    scale = Vector((size.x / span.x, size.y / span.y, size.z / span.z))
    lattice_obj.scale = scale
    lattice_obj.location = (
        bbox_min.x - scale.x * cmin.x,
        bbox_min.y - scale.y * cmin.y,
        bbox_min.z - scale.z * cmin.z,
    )
    is_2d = bool(entry.get("is_2d", False))
    sub2d = int(entry.get("subdivide2d", 24))
    sub3d = int(entry.get("subdivide3d", 0))
    auto3d = bool(entry.get("auto_subdivide3d", True))
    for obj in meshes:
        if obj.type != "MESH":
            continue
        if is_2d:
            divisions = max(2, sub2d)
            levels = max(1, min(6, int(math.ceil(math.log2(divisions)))))
        elif auto3d:
            target_div = sub3d if sub3d > 0 else max(2, max(cx, cy, cz) * 4)
            levels = max(1, min(6, int(math.ceil(math.log2(max(2, target_div))))))
        else:
            levels = 0
        if levels > 0:
            sub = obj.modifiers.new(name="IY Deform Subdivide", type="SUBSURF")
            sub.subdivision_type = "SIMPLE"
            sub.levels = levels
            sub.render_levels = levels
        modifier = obj.modifiers.new(name="IY Mesh Deform", type="LATTICE")
        modifier.object = lattice_obj


def _studio_effects_iy_primitive(scene, kind, name, matrix, collection):
    import bmesh
    import bpy
    from mathutils import Matrix

    bm = bmesh.new()
    if kind == 10:
        bmesh_verts = [
            (-0.5, -0.5, -0.5), (0.5, -0.5, -0.5), (0.5, 0.5, -0.5), (-0.5, 0.5, -0.5),
            (-0.5, -0.5, 0.5), (0.5, -0.5, 0.5), (0.5, 0.5, 0.5), (-0.5, 0.5, 0.5),
        ]
        bmesh_faces = [
            (0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4),
            (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7),
        ]
        verts = [bm.verts.new(v) for v in bmesh_verts]
        for face in bmesh_faces:
            bm.faces.new([verts[i] for i in face])
    elif kind == 12:
        bmesh.ops.create_icosphere(bm, subdivisions=2, radius=0.5)
    elif kind == 13:
        bmesh.ops.create_circle(bm, cap_ends=True, cap_tris=False, segments=24, radius=0.5)
    elif kind == 14:
        bmesh.ops.create_cone(bm, cap_ends=True, cap_tris=False, segments=24, radius1=0.5, radius2=0.5, depth=1.0)
    elif kind == 15:
        bmesh.ops.create_cone(bm, cap_ends=True, cap_tris=False, segments=24, radius1=0.5, radius2=0.0, depth=1.0)
    elif kind == 16:
        major, minor, seg_u, seg_v = 0.35, 0.15, 24, 12
        ring_verts = []
        for i in range(seg_u):
            u = 2.0 * math.pi * i / seg_u
            ring = []
            for j in range(seg_v):
                v = 2.0 * math.pi * j / seg_v
                r = major + minor * math.cos(v)
                ring.append(bm.verts.new((r * math.cos(u), r * math.sin(u), minor * math.sin(v))))
            ring_verts.append(ring)
        for i in range(seg_u):
            for j in range(seg_v):
                a = ring_verts[i][j]
                b = ring_verts[(i + 1) % seg_u][j]
                c = ring_verts[(i + 1) % seg_u][(j + 1) % seg_v]
                d = ring_verts[i][(j + 1) % seg_v]
                bm.faces.new((a, b, c, d))
    else:
        bmesh.ops.create_uvsphere(bm, u_segments=24, v_segments=16, radius=0.5)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    collection.objects.link(obj)
    obj.matrix_world = matrix
    obj.hide_render = True
    try:
        obj.hide_set(True)
    except RuntimeError:
        pass
    return obj


def _studio_effects_iy_apply_modifier(scene, obj, mod_spec, entry):
    import bpy
    from mathutils import Euler, Matrix, Vector

    kind = mod_spec.get("kind")
    if kind == "simple_deform":
        mod = obj.modifiers.new(name="IY SimpleDeform", type="SIMPLE_DEFORM")
        mod.deform_method = {0: "TWIST", 1: "BEND", 2: "TAPER", 3: "STRETCH"}.get(int(mod_spec.get("mode", 0)), "TWIST")
        mod.deform_axis = {0: "X", 1: "Y", 2: "Z"}.get(int(mod_spec.get("axis", 1)), "Y")
        mod.angle = math.radians(float(mod_spec.get("angle", 45.0)))
        mod.factor = float(mod_spec.get("factor", 0.5))
        mod.limits = (float(mod_spec.get("limit_min", 0.0)), float(mod_spec.get("limit_max", 1.0)))
        mod.lock_x = bool(mod_spec.get("lock_x", False))
        mod.lock_y = bool(mod_spec.get("lock_y", False))
        mod.lock_z = bool(mod_spec.get("lock_z", False))
    elif kind == "mirror":
        mod = obj.modifiers.new(name="IY Mirror", type="MIRROR")
        axes = (bool(mod_spec.get("mirror_x", True)), bool(mod_spec.get("mirror_y", False)), bool(mod_spec.get("mirror_z", False)))
        bisect = (bool(mod_spec.get("bisect_x", False)), bool(mod_spec.get("bisect_y", False)), bool(mod_spec.get("bisect_z", False)))
        flip = (bool(mod_spec.get("flip_x", False)), bool(mod_spec.get("flip_y", False)), bool(mod_spec.get("flip_z", False)))
        for i in range(3):
            mod.use_axis[i] = axes[i]
            mod.use_bisect_axis[i] = bisect[i]
            mod.use_bisect_flip_axis[i] = flip[i]
        mod.use_clip = bool(mod_spec.get("clip", False))
        mod.use_mirror_merge = bool(mod_spec.get("merge", True))
        mod.merge_threshold = float(mod_spec.get("merge_threshold", 0.002))
    elif kind == "solidify":
        mod = obj.modifiers.new(name="IY Solidify", type="SOLIDIFY")
        mod.thickness = float(mod_spec.get("thickness", 0.08))
        mod.offset = float(mod_spec.get("offset", -1.0))
        mod.use_rim = bool(mod_spec.get("fill_rim", True))
        mod.use_rim_only = bool(mod_spec.get("only_rim", False))
        mod.use_even_offset = bool(mod_spec.get("even_thickness", True))
        mod.use_flip_normals = bool(mod_spec.get("flip_normals", False))
        mod.material_offset = int(mod_spec.get("material_offset", 0))
        mod.material_offset_rim = int(mod_spec.get("rim_material_offset", 0))
    elif kind == "array":
        mod = obj.modifiers.new(name="IY Array", type="ARRAY")
        mod.count = int(mod_spec.get("count", 3))
        mod.use_relative_offset = bool(mod_spec.get("use_relative", True))
        mod.relative_offset_displace = tuple(mod_spec.get("rel", [1.1, 0.0, 0.0]))
        mod.use_constant_offset = bool(mod_spec.get("use_constant", False))
        mod.constant_offset_displace = tuple(mod_spec.get("const", [0.0, 0.0, 0.0]))
        if hasattr(mod, "use_merge_vertices"):
            mod.use_merge_vertices = bool(mod_spec.get("merge", False))
        mod.merge_threshold = float(mod_spec.get("merge_threshold", 0.002))
    elif kind == "bevel":
        mod = obj.modifiers.new(name="IY Bevel", type="BEVEL")
        mod.width = float(mod_spec.get("amount", 0.08))
        mod.segments = int(mod_spec.get("segments", 2))
        mod.limit_method = "ANGLE"
        mod.angle_limit = math.radians(float(mod_spec.get("angle_limit", 30.0)))
        mod.profile = float(mod_spec.get("profile", 0.5))
        mod.use_clamp_overlap = bool(mod_spec.get("clamp_overlap", True))
    elif kind == "displace":
        mod = obj.modifiers.new(name="IY Displace", type="DISPLACE")
        tex_kind = int(mod_spec.get("texture", 0))
        tex_type = {0: "CLOUDS", 1: "VORONOI", 2: "MARBLE", 3: "CHECKER", 4: "IMAGE"}.get(tex_kind, "CLOUDS")
        texture = bpy.data.textures.new(f"{obj.name}_IYDisplace", type=tex_type)
        if hasattr(texture, "noise_scale"):
            texture.noise_scale = float(mod_spec.get("scale", 4.0))
        if hasattr(texture, "noise_depth"):
            texture.noise_depth = int(round(float(mod_spec.get("detail", 2.0))))
        if tex_kind == 4 and mod_spec.get("image"):
            try:
                texture.image = bpy.data.images.load(mod_spec["image"], check_existing=True)
            except (RuntimeError, OSError):
                pass
        mod.texture = texture
        mod.mid_level = float(mod_spec.get("midlevel", 0.5))
        direction = int(mod_spec.get("direction", 0))
        strength = float(mod_spec.get("strength", 0.15))
        mod.direction = {0: "NORMAL", 1: "X", 2: "Y", 3: "Z"}.get(direction, "NORMAL")
        mod.strength = -strength if direction == 2 else strength
        offset = mod_spec.get("offset", [0.0, 0.0, 0.0])
        if int(mod_spec.get("coord", 0)) == 1:
            mod.texture_coords = "UV"
        elif any(abs(v) > 1e-6 for v in offset):
            empty = bpy.data.objects.new(f"{obj.name}_IYDisplaceOffset", None)
            obj.users_collection[0].objects.link(empty)
            empty.location = offset
            empty.hide_render = True
            mod.texture_coords = "OBJECT"
            mod.texture_coords_object = empty
        else:
            mod.texture_coords = "LOCAL"
    elif kind == "subdivision":
        mod = obj.modifiers.new(name="IY Subdivision", type="SUBSURF")
        mod.levels = int(mod_spec.get("levels", 1))
        mod.render_levels = mod.levels
        mod.subdivision_type = "CATMULL_CLARK" if mod_spec.get("catmull_clark", True) else "SIMPLE"
        if mod_spec.get("smooth_shading", True) and obj.type == "MESH":
            for poly in obj.data.polygons:
                poly.use_smooth = True
    elif kind == "triangulate":
        mod = obj.modifiers.new(name="IY Triangulate", type="TRIANGULATE")
        mod.quad_method = {0: "BEAUTY", 1: "FIXED", 2: "ALTERNATE", 3: "SHORTEST_DIAGONAL", 4: "LONGEST_DIAGONAL"}.get(int(mod_spec.get("quad_method", 0)), "BEAUTY")
        mod.ngon_method = {0: "BEAUTY", 1: "CLIP"}.get(int(mod_spec.get("ngon_method", 0)), "BEAUTY")
        mod.min_vertices = int(mod_spec.get("min_vertices", 4))
        mod.keep_custom_normals = bool(mod_spec.get("keep_normals", False))
    elif kind in ("boolean", "shrinkwrap"):
        operand = None
        if int(mod_spec.get("target_source", 1)) == 0 and mod_spec.get("target_object"):
            operand = scene.objects.get(mod_spec["target_object"])
        if operand is None:
            pos = mod_spec.get("target_pos", [0.25, 0.25, 0.25])
            rot = mod_spec.get("target_rot", [0.0, 0.0, 0.0])
            scale = mod_spec.get("target_scale", [0.7, 0.7, 0.7])
            local = (
                Matrix.Translation(Vector(pos))
                @ Euler(tuple(math.radians(v) for v in rot), "XYZ").to_matrix().to_4x4()
                @ Matrix.Diagonal((scale[0], scale[1], scale[2], 1.0))
            )
            collection = obj.users_collection[0] if obj.users_collection else scene.collection
            operand = _studio_effects_iy_primitive(
                scene, int(mod_spec.get("target_primitive", 11)),
                f"{obj.name}_IYTarget", obj.matrix_world @ local, collection,
            )
        if operand is None:
            return
        if kind == "boolean":
            mod = obj.modifiers.new(name="IY Boolean", type="BOOLEAN")
            mod.operation = {0: "DIFFERENCE", 1: "UNION", 2: "INTERSECT"}.get(int(mod_spec.get("operation", 0)), "DIFFERENCE")
            mod.object = operand
        else:
            mod = obj.modifiers.new(name="IY Shrinkwrap", type="SHRINKWRAP")
            mod.target = operand
            mode = int(mod_spec.get("mode", 0))
            mod.wrap_method = {0: "NEAREST_SURFACEPOINT", 1: "PROJECT", 2: "NEAREST_VERTEX", 3: "PROJECT"}.get(mode, "NEAREST_SURFACEPOINT")
            snap = int(mod_spec.get("snap", 0))
            wrap_mode = {0: "ON_SURFACE", 1: "OUTSIDE_SURFACE", 2: "INSIDE", 3: "OUTSIDE"}.get(snap, "ON_SURFACE")
            try:
                mod.wrap_mode = wrap_mode
            except TypeError:
                pass
            mod.offset = float(mod_spec.get("offset", 0.01))
            if mode in (1, 3):
                axis = int(mod_spec.get("axis", 4))
                mod.use_project_x = axis in (0, 3)
                mod.use_project_y = axis in (1, 4)
                mod.use_project_z = axis in (2, 5)
                mod.use_negative_direction = True
                mod.use_positive_direction = True


def _studio_effects_iy_modifiers(scene, entry):
    target = _studio_effects_iy_target(scene, entry.get("target"))
    meshes = _studio_effects_iy_meshes(target) or [target]
    for mod_spec in entry.get("modifiers", []):
        for obj in meshes:
            if obj.type != "MESH":
                continue
            _studio_effects_iy_apply_modifier(scene, obj, mod_spec, entry)


def _studio_effects_iy_particle_shape(scene, shape_mode, name, color_hex, emissive, blend_mode):
    import bpy

    verts = []
    faces = []
    if shape_mode in (0, 1):
        segments = 24
        for i in range(segments):
            angle = 2.0 * math.pi * i / segments
            verts.append((0.5 * math.cos(angle), 0.5 * math.sin(angle), 0.0))
        faces.append(tuple(range(segments)))
    elif shape_mode == 2:
        for i in range(10):
            angle = 2.0 * math.pi * i / 10
            radius = 0.5 if i % 2 == 0 else 0.22
            verts.append((radius * math.cos(angle), radius * math.sin(angle), 0.0))
        faces.append(tuple(range(10)))
    elif shape_mode == 3:
        for i in range(12):
            angle = 2.0 * math.pi * i / 12
            verts.append((0.5 * math.cos(angle), 0.32 * math.sin(angle), 0.0))
        faces.append(tuple(range(12)))
    elif shape_mode == 4:
        verts = [(-0.5, 0.0, 0.0), (0.0, 0.5, 0.0), (0.5, 0.0, 0.0), (0.0, -0.5, 0.0)]
        faces = [(0, 1, 2, 3)]
    elif shape_mode == 5:
        segments = 24
        for i in range(segments):
            angle = 2.0 * math.pi * i / segments
            verts.append((0.5 * math.cos(angle), 0.5 * math.sin(angle), 0.0))
            verts.append((0.3 * math.cos(angle), 0.3 * math.sin(angle), 0.0))
        for i in range(segments):
            a = i * 2
            b = ((i + 1) % segments) * 2
            faces.append((a, b, b + 1, a + 1))
    elif shape_mode == 8:
        verts = [
            (-0.5, -0.5, -0.5), (0.5, -0.5, -0.5), (0.5, 0.5, -0.5), (-0.5, 0.5, -0.5),
            (-0.5, -0.5, 0.5), (0.5, -0.5, 0.5), (0.5, 0.5, 0.5), (-0.5, 0.5, 0.5),
        ]
        faces = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]
    elif shape_mode == 9:
        verts = [(0.0, 0.0, 0.5), (0.0, 0.0, -0.5), (0.5, 0.0, 0.0), (-0.5, 0.0, 0.0),
                 (0.0, 0.5, 0.0), (0.0, -0.5, 0.0)]
        faces = [(0, 2, 4), (0, 4, 3), (0, 3, 5), (0, 5, 2), (1, 4, 2), (1, 3, 4), (1, 5, 3), (1, 2, 5)]
    else:
        verts = [(-0.5, -0.5, 0.0), (0.5, -0.5, 0.0), (0.5, 0.5, 0.0), (-0.5, 0.5, 0.0)]
        faces = [(0, 1, 2, 3)]
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(verts, [], faces)
    if shape_mode == 0:
        for poly in mesh.polygons:
            poly.use_smooth = True
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    scene.collection.objects.link(obj)
    obj.hide_render = True
    try:
        obj.hide_set(True)
    except RuntimeError:
        pass
    color = _studio_effects_iy_color(color_hex)
    mat = bpy.data.materials.new(f"{name}_mat")
    mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    bsdf = next((node for node in nodes if node.type == "BSDF_PRINCIPLED"), None)
    if bsdf is not None:
        bsdf.inputs["Base Color"].default_value = (color[0], color[1], color[2], 1.0)
        bsdf.inputs["Roughness"].default_value = 0.6
        if emissive > 0.0 or blend_mode == 1:
            _studio_effects_iy_set_input(bsdf, ("Emission Color", "Emission"), (color[0], color[1], color[2], 1.0))
            _studio_effects_iy_set_input(bsdf, ("Emission Strength",), max(emissive, 1.0 if blend_mode == 1 else 0.0))
        if color[3] < 0.999:
            bsdf.inputs["Alpha"].default_value = color[3]
    mat.use_backface_culling = False
    if color[3] < 0.999 or blend_mode == 1:
        if hasattr(mat, "surface_render_method"):
            mat.surface_render_method = "BLENDED"
        else:
            mat.blend_method = "BLEND"
    mesh.materials.append(mat)
    return obj


def _studio_effects_iy_particles(scene, entry):
    import bpy
    from mathutils import Matrix

    target = _studio_effects_iy_target(scene, entry.get("target"))
    count = max(1, int(entry.get("count", 150)))
    seed = float(entry.get("seed", 1))
    show_original = bool(entry.get("show_original", False))
    cast_shadow = bool(entry.get("cast_shadow", False))
    shape_mode = int(entry.get("shape_mode", 6))
    proto_name = f"{target.name}_IYParticleProto"
    if shape_mode == 6 and target.type == "MESH":
        proto_mesh = target.data.copy()
        proto = bpy.data.objects.new(proto_name, proto_mesh)
        scene.collection.objects.link(proto)
        proto.matrix_world = Matrix.Identity(4)
        proto.hide_render = True
        try:
            proto.hide_set(True)
        except RuntimeError:
            pass
        if hasattr(proto, "visible_shadow"):
            proto.visible_shadow = cast_shadow
    else:
        proto = _studio_effects_iy_particle_shape(
            scene, shape_mode, proto_name, entry.get("color_start", "#ffffffff"),
            float(entry.get("emissive", 0.0)), int(entry.get("blend_mode", 0)),
        )
        if hasattr(proto, "visible_shadow"):
            proto.visible_shadow = cast_shadow

    if target.type == "MESH":
        host = target
        join_original = show_original
    else:
        mesh = bpy.data.meshes.new(f"{target.name}_IYParticlesMesh")
        host = bpy.data.objects.new(f"{target.name}_IYParticles", mesh)
        collection = target.users_collection[0] if target.users_collection else scene.collection
        collection.objects.link(host)
        host.matrix_world = target.matrix_world.copy()
        join_original = False
        if not show_original:
            target.hide_render = True
            for child in target.children_recursive:
                child.hide_render = True

    group, nodes, links, group_in, group_out = _studio_effects_group(f"{target.name}_IYParticles")

    def math_node(op, a, b=None):
        return _studio_effects_math(nodes, links, op, a, b)

    def vec_node(op, a, b=None):
        return _studio_effects_vmath(nodes, links, op, a, b)

    def combine(x, y, z):
        return _studio_effects_combine(nodes, links, x, y, z)

    index = nodes.new("GeometryNodeInputIndex")
    base_salt = seed * 13.37 + 0.25

    def rand(salt):
        node = nodes.new("ShaderNodeTexWhiteNoise")
        node.noise_dimensions = "1D"
        w = math_node("ADD", index.outputs[0], base_salt + salt)
        links.new(w, node.inputs["W"])
        return node.outputs["Value"]

    def rand_vec(salt):
        node = nodes.new("ShaderNodeTexWhiteNoise")
        node.noise_dimensions = "1D"
        w = math_node("ADD", index.outputs[0], base_salt + salt)
        links.new(w, node.inputs["W"])
        return node.outputs["Color"]

    def scale_vec(vec, scalar):
        return vec_node("MULTIPLY", vec, combine(scalar, scalar, scalar))

    def two_minus_one(value):
        return math_node("ADD", math_node("MULTIPLY", value, 2.0), -1.0)

    inv_scale = [1.0 / abs(v) if abs(v) > 1e-6 else 1.0 for v in host.scale]
    avg_scale = (abs(host.scale.x) + abs(host.scale.y) + abs(host.scale.z)) / 3.0
    if avg_scale <= 1e-6:
        avg_scale = 1.0
    inv_avg = 1.0 / avg_scale

    def local_vec(values):
        return (
            float(values[0]) / 100.0 * inv_scale[0],
            float(values[1]) / 100.0 * inv_scale[1],
            float(values[2]) / 100.0 * inv_scale[2],
        )

    emission_mode = int(entry.get("emission_mode", 0))
    fps = float(entry.get("fps", 30.0))
    if fps <= 1e-6:
        fps = 30.0
    life = max(0.05, float(entry.get("lifetime", 3.5)))
    if emission_mode == 2:
        life = max(0.05, float(entry.get("travel_time", 120.0)) / fps)
    time_scale = float(entry.get("time_scale", 1.0))
    scene_time = nodes.new("GeometryNodeInputSceneTime").outputs["Seconds"]
    time_scaled = math_node("MULTIPLY", scene_time, time_scale) if time_scale != 1.0 else scene_time
    prewarm = bool(entry.get("prewarm", True))
    burst = bool(entry.get("burst", False))
    if emission_mode == 2:
        cycle_sec = max(0.05, float(entry.get("cycle_time", 2.0)) / fps)
        phase = math_node("MODULO", math_node("MULTIPLY", index.outputs[0], cycle_sec), life)
        if bool(entry.get("loop", True)):
            prewarm = True
    else:
        phase = math_node("MULTIPLY", rand(1.0), life)
    if prewarm:
        age = math_node("MODULO", math_node("ADD", time_scaled, phase), life)
        alive = None
    elif burst:
        stagger = float(entry.get("burst_stagger", 0.05))
        delay = math_node("MULTIPLY", index.outputs[0], stagger / max(1, count))
        age_raw = math_node("SUBTRACT", time_scaled, delay)
        age = math_node("MINIMUM", math_node("MAXIMUM", age_raw, 0.0), life)
        alive = math_node("MULTIPLY", math_node("GREATER_THAN", age_raw, 0.0), math_node("LESS_THAN", age_raw, life))
    else:
        age_raw = math_node("SUBTRACT", time_scaled, phase)
        age = math_node("MODULO", math_node("MAXIMUM", age_raw, 0.0), life)
        alive = math_node("GREATER_THAN", age_raw, 0.0)
    life_t = math_node("MINIMUM", math_node("MAXIMUM", math_node("DIVIDE", age, life), 0.0), 1.0)

    u1, u2, u3 = rand(10.0), rand(11.0), rand(12.0)
    size = entry.get("emitter_size", [800.0, 500.0, 400.0])
    hx = float(size[0]) / 200.0 * inv_scale[0]
    hy = float(size[1]) / 200.0 * inv_scale[1]
    hz = float(size[2]) / 200.0 * inv_scale[2]
    emitter_shape = int(entry.get("emitter_shape", 0))
    if emitter_shape == 0 or emitter_shape == 6:
        ex = math_node("MULTIPLY", two_minus_one(u1), hx)
        ey = math_node("MULTIPLY", two_minus_one(u2), hy)
        ez = math_node("MULTIPLY", two_minus_one(u3), hz)
    elif emitter_shape in (1, 2):
        zc = two_minus_one(u1)
        phi = math_node("MULTIPLY", u2, 2.0 * math.pi)
        rsin = math_node("SQRT", math_node("MAXIMUM", math_node("SUBTRACT", 1.0, math_node("MULTIPLY", zc, zc)), 0.0))
        rad = math_node("POWER", u3, 1.0 / 3.0) if emitter_shape == 1 else 1.0
        ex = math_node("MULTIPLY", math_node("MULTIPLY", math_node("MULTIPLY", rsin, math_node("COSINE", phi)), rad), hx)
        ey = math_node("MULTIPLY", math_node("MULTIPLY", math_node("MULTIPLY", zc, -1.0), rad), hy)
        ez = math_node("MULTIPLY", math_node("MULTIPLY", math_node("MULTIPLY", rsin, math_node("SINE", phi)), rad), hz)
    elif emitter_shape == 3:
        ang = math_node("MULTIPLY", u1, 2.0 * math.pi)
        rad = math_node("ADD", 0.85, math_node("MULTIPLY", u2, 0.30))
        ex = math_node("MULTIPLY", math_node("MULTIPLY", math_node("COSINE", ang), rad), hx)
        ey = math_node("MULTIPLY", math_node("MULTIPLY", two_minus_one(u3), hy), 0.2)
        ey = math_node("MULTIPLY", ey, -1.0)
        ez = math_node("MULTIPLY", math_node("MULTIPLY", math_node("SINE", ang), rad), hz)
    elif emitter_shape == 4:
        ex = math_node("MULTIPLY", two_minus_one(u1), hx)
        ey = hy
        ez = math_node("MULTIPLY", two_minus_one(u3), hz)
    elif emitter_shape == 5:
        ex = math_node("MULTIPLY", two_minus_one(u1), 0.02 * inv_scale[0])
        ey = math_node("MULTIPLY", two_minus_one(u2), -0.02 * inv_scale[1])
        ez = math_node("MULTIPLY", two_minus_one(u3), 0.02 * inv_scale[2])
    else:
        ex, ey, ez = 0.0, 0.0, 0.0
    emitter = combine(ex, ey, ez)
    start_const = local_vec(entry.get("start", [0.0, 0.0, 0.0]))
    p0 = vec_node("ADD", emitter, start_const)
    rand_pos_enabled = entry.get("random_pos_enabled", [False, False, False])
    if any(rand_pos_enabled):
        ranges = entry.get("random_start_pos_range", [0.0, 0.0, 0.0])
        offsets = []
        for axis in range(3):
            if rand_pos_enabled[axis]:
                val = math_node(
                    "MULTIPLY",
                    math_node("SUBTRACT", rand(60.0 + axis), 0.5),
                    float(ranges[axis]) / 100.0 * inv_scale[axis],
                )
            else:
                val = 0.0
            offsets.append(val)
        p0 = vec_node("ADD", p0, combine(*offsets))

    emit_dir = entry.get("emit_direction", [0.0, -1.0, 0.0])
    speed_local = float(entry.get("speed", 90.0)) / 100.0 * inv_avg
    spread_factor = math.sin(math.radians(float(entry.get("spread", 180.0))) * 0.5)
    random_dir = vec_node("SUBTRACT", vec_node("MULTIPLY", rand_vec(20.0), (2.0, 2.0, 2.0)), (1.0, 1.0, 1.0))
    direction = vec_node("ADD", tuple(emit_dir), vec_node("MULTIPLY", random_dir, (spread_factor, spread_factor, spread_factor)))
    direction = vec_node("NORMALIZE", direction)
    speed_random = float(entry.get("speed_random", 0.4))
    speed_var = math_node(
        "MAXIMUM",
        math_node(
            "MULTIPLY",
            speed_local,
            math_node("ADD", 1.0, math_node("MULTIPLY", two_minus_one(rand(15.0)), speed_random)),
        ),
        0.0,
    )
    v0 = scale_vec(direction, speed_var)
    gravity = local_vec(entry.get("gravity", [0.0, 60.0, 0.0]))

    calc_mode = int(entry.get("calculation_mode", 0))
    if calc_mode == 1:
        end_const = local_vec(entry.get("end", [0.0, 0.0, 0.0]))
        p1 = vec_node("ADD", emitter, end_const)
        if any(rand_pos_enabled):
            ranges = entry.get("random_end_pos_range", [0.0, 0.0, 0.0])
            offsets = []
            for axis in range(3):
                if rand_pos_enabled[axis]:
                    val = math_node(
                        "MULTIPLY",
                        math_node("SUBTRACT", rand(63.0 + axis), 0.5),
                        float(ranges[axis]) / 100.0 * inv_scale[axis],
                    )
                else:
                    val = 0.0
                offsets.append(val)
            p1 = vec_node("ADD", p1, combine(*offsets))
        air = max(0.0, float(entry.get("air_resistance", 0.0)))
        if air > 1e-3:
            k_e = min(1.0, air) * 6.0
            denom = max(1e-4, 1.0 - math.exp(-k_e))
            u = math_node(
                "DIVIDE",
                math_node("SUBTRACT", 1.0, math_node("POWER", 2.718281828459045, math_node("MULTIPLY", -k_e, life_t))),
                denom,
            )
        else:
            u = life_t
        pos = vec_node("ADD", p0, scale_vec(vec_node("SUBTRACT", p1, p0), u))
        g_term = (
            math_node("SUBTRACT", math_node("MULTIPLY", life_t, life_t), life_t)
            if entry.get("gravity_arrive_at_end", True)
            else math_node("MULTIPLY", life_t, life_t)
        )
        pos = vec_node("ADD", pos, scale_vec(gravity, g_term))
        velocity = scale_vec(vec_node("SUBTRACT", p1, p0), math_node("DIVIDE", 1.0, life))
    else:
        drag = max(0.0, float(entry.get("drag", 0.0)))
        if drag > 1e-4:
            exp_term = math_node("POWER", 2.718281828459045, math_node("MULTIPLY", -drag, age))
            pos_term_v = math_node("DIVIDE", math_node("SUBTRACT", 1.0, exp_term), drag)
            pos_term_g = math_node("DIVIDE", math_node("SUBTRACT", age, pos_term_v), drag)
        else:
            pos_term_v = age
            pos_term_g = math_node("MULTIPLY", math_node("MULTIPLY", age, age), 0.5)
        pos = vec_node("ADD", p0, vec_node("ADD", scale_vec(v0, pos_term_v), scale_vec(gravity, pos_term_g)))
        velocity = vec_node("ADD", scale_vec(v0, math_node("POWER", 2.718281828459045, math_node("MULTIPLY", -drag, age))), scale_vec(gravity, pos_term_v))

    curve_range = float(entry.get("curve_range", 0.0))
    if abs(curve_range) > 1e-3:
        curve_vec = vec_node("MULTIPLY", vec_node("SUBTRACT", rand_vec(66.0), (0.5, 0.5, 0.5)), (
            curve_range / 100.0 * inv_scale[0],
            curve_range / 100.0 * inv_scale[1],
            curve_range / 100.0 * inv_scale[2],
        ))
        arch = math_node("MULTIPLY", math_node("MULTIPLY", life_t, math_node("SUBTRACT", 1.0, life_t)), 4.0)
        pos = vec_node("ADD", pos, scale_vec(curve_vec, arch))

    age_ramp = math_node("MINIMUM", math_node("MULTIPLY", age, 4.0), 1.0)
    turbulence = float(entry.get("turbulence_strength", 0.0))
    if turbulence > 1e-4:
        w = float(entry.get("turbulence_freq", 0.8)) * 2.0 * math.pi
        phx = math_node("MULTIPLY", rand(30.0), 2.0 * math.pi)
        phy = math_node("MULTIPLY", rand(31.0), 2.0 * math.pi)
        phz = math_node("MULTIPLY", rand(32.0), 2.0 * math.pi)
        tx = math_node("SINE", math_node("ADD", math_node("MULTIPLY", age, w), phx))
        ty = math_node("SINE", math_node("ADD", math_node("MULTIPLY", age, w * 0.83), phy))
        tz = math_node("COSINE", math_node("ADD", math_node("MULTIPLY", age, w * 0.71), phz))
        amp = turbulence / 100.0 * inv_avg
        tvec = combine(math_node("MULTIPLY", tx, amp), math_node("MULTIPLY", ty, amp), math_node("MULTIPLY", tz, amp))
        pos = vec_node("ADD", pos, scale_vec(tvec, age_ramp))
    flutter = float(entry.get("flutter_strength", 0.0))
    if flutter > 1e-4:
        fw = 4.2
        fx = math_node("SINE", math_node("ADD", math_node("MULTIPLY", age, fw), math_node("MULTIPLY", rand(40.0), 2.0 * math.pi)))
        fy = math_node("SINE", math_node("ADD", math_node("MULTIPLY", age, fw * 1.3), math_node("MULTIPLY", rand(41.0), 2.0 * math.pi)))
        fz = math_node("COSINE", math_node("ADD", math_node("MULTIPLY", age, fw * 0.9), math_node("MULTIPLY", rand(42.0), 2.0 * math.pi)))
        amp = flutter / 100.0 * inv_avg
        fvec = combine(math_node("MULTIPLY", fx, amp), math_node("MULTIPLY", fy, amp), math_node("MULTIPLY", fz, amp))
        pos = vec_node("ADD", pos, scale_vec(fvec, age_ramp))

    base_size = float(entry.get("size_base", 40.0)) / 100.0 * inv_avg
    scale_start = entry.get("scale_start", [1.0, 1.0, 1.0])
    scale_end = entry.get("scale_end", [1.0, 1.0, 1.0])
    random_scale = bool(entry.get("random_scale_enabled", False))
    scale_components = []
    for axis in range(3):
        s = math_node(
            "ADD",
            float(scale_start[axis]),
            math_node("MULTIPLY", float(scale_end[axis]) - float(scale_start[axis]), life_t),
        )
        if random_scale:
            rand_scale = float(entry.get("random_start_scale_range", 0.0))
            s = math_node("MULTIPLY", s, math_node("ADD", 1.0, math_node("MULTIPLY", two_minus_one(rand(30.0 + axis)), rand_scale)))
        scale_components.append(math_node("MULTIPLY", s, base_size))
    opacity = math_node(
        "ADD",
        float(entry.get("start_opacity", 1.0)),
        math_node("MULTIPLY", float(entry.get("end_opacity", 1.0)) - float(entry.get("start_opacity", 1.0)), life_t),
    )
    fade_in = float(entry.get("fade_in", 0.0))
    if fade_in > 1e-4:
        opacity = math_node("MULTIPLY", opacity, math_node("MINIMUM", math_node("DIVIDE", life_t, fade_in), 1.0))
    fade_out = float(entry.get("fade_out", 0.0))
    if fade_out > 1e-4:
        opacity = math_node(
            "MULTIPLY",
            opacity,
            math_node("MINIMUM", math_node("DIVIDE", math_node("SUBTRACT", 1.0, life_t), fade_out), 1.0),
        )
    if entry.get("random_opacity"):
        opacity = math_node(
            "MULTIPLY",
            opacity,
            math_node(
                "ADD",
                float(entry.get("random_opacity_min", 0.5)),
                math_node(
                    "MULTIPLY",
                    float(entry.get("random_opacity_max", 1.0)) - float(entry.get("random_opacity_min", 0.5)),
                    rand(43.0),
                ),
            ),
        )
    if alive is not None:
        opacity = math_node("MULTIPLY", opacity, alive)
    opacity = math_node("MAXIMUM", opacity, 0.0)
    scale_vec_out = combine(
        math_node("MULTIPLY", scale_components[0], opacity),
        math_node("MULTIPLY", scale_components[1], opacity),
        math_node("MULTIPLY", scale_components[2], opacity),
    )

    orientation = int(entry.get("orientation_mode", 2))
    rotation_socket = None
    if orientation in (0, 3) and scene.camera is not None:
        cam_info = nodes.new("GeometryNodeObjectInfo")
        cam_info.transform_space = "ORIGINAL"
        cam_info.inputs["Object"].default_value = scene.camera
        to_cam = vec_node("SUBTRACT", cam_info.outputs["Location"], pos)
        if orientation == 3:
            sep = nodes.new("ShaderNodeSeparateXYZ")
            links.new(to_cam, sep.inputs[0])
            to_cam = combine(sep.outputs["X"], 0.0, sep.outputs["Z"])
        align = nodes.new("FunctionNodeAlignRotationToVector")
        align.inputs["Factor"].default_value = 1.0
        links.new(to_cam, align.inputs["Vector"])
        rotation_socket = align.outputs["Rotation"]
    elif orientation in (1, 4):
        vel = velocity
        if orientation == 4:
            sep = nodes.new("ShaderNodeSeparateXYZ")
            links.new(vel, sep.inputs[0])
            vel = combine(sep.outputs["X"], 0.0, sep.outputs["Z"])
        align = nodes.new("FunctionNodeAlignRotationToVector")
        align.inputs["Factor"].default_value = 1.0
        links.new(vel, align.inputs["Vector"])
        rotation_socket = align.outputs["Rotation"]
    else:
        rot_start = entry.get("rot_start", [0.0, 0.0, 0.0])
        rot_end = entry.get("rot_end", [0.0, 0.0, 0.0])
        spin = float(entry.get("rotation_speed", 90.0))
        components = []
        for axis in range(3):
            deg = math_node(
                "ADD",
                float(rot_start[axis]),
                math_node("MULTIPLY", float(rot_end[axis]) - float(rot_start[axis]), life_t),
            )
            if abs(spin) > 1e-4:
                spin_deg = math_node(
                    "MULTIPLY",
                    math_node("MULTIPLY", two_minus_one(rand(50.0 + axis)), spin),
                    age,
                )
                deg = math_node("ADD", deg, spin_deg)
            if entry.get("random_rot_enabled", [False, False, False])[axis]:
                rng = entry.get("random_start_rot_range", [0.0, 0.0, 0.0])[axis]
                deg = math_node(
                    "ADD",
                    deg,
                    math_node("MULTIPLY", two_minus_one(rand(53.0 + axis)), float(rng) * 0.5),
                )
            components.append(math_node("MULTIPLY", deg, math.pi / 180.0))
        euler = nodes.new("FunctionNodeEulerToRotation")
        links.new(combine(*components), euler.inputs["Euler"])
        rotation_socket = euler.outputs["Rotation"]

    points = nodes.new("GeometryNodePoints")
    points.inputs["Count"].default_value = count
    points.inputs["Radius"].default_value = 0.0
    links.new(pos, points.inputs["Position"])

    info = nodes.new("GeometryNodeObjectInfo")
    info.transform_space = "ORIGINAL"
    info.inputs["Object"].default_value = proto
    instances = nodes.new("GeometryNodeInstanceOnPoints")
    links.new(points.outputs[0], instances.inputs["Points"])
    links.new(info.outputs["Geometry"], instances.inputs["Instance"])
    links.new(scale_vec_out, instances.inputs["Scale"])
    if rotation_socket is not None:
        links.new(rotation_socket, instances.inputs["Rotation"])

    if join_original:
        join = nodes.new("GeometryNodeJoinGeometry")
        links.new(group_in.outputs[0], join.inputs[0])
        links.new(instances.outputs[0], join.inputs[0])
        links.new(join.outputs[0], group_out.inputs[0])
    else:
        links.new(instances.outputs[0], group_out.inputs[0])

    _studio_effects_add_gn_modifier(host, f"{target.name}_IYParticles", group)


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
        "iy_cube": _studio_effects_iy_cube,
        "iy_sphere": _studio_effects_iy_cube,
        "iy_extrusion": _studio_effects_iy_extrusion,
        "iy_material": _studio_effects_iy_material,
        "iy_particles": _studio_effects_iy_particles,
        "iy_modifiers": _studio_effects_iy_modifiers,
        "iy_center": _studio_effects_iy_center,
        "iy_mesh_deform": _studio_effects_iy_mesh_deform,
        "iy_outline": _studio_effects_iy_outline,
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
