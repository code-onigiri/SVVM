"""Iyahon D3D model rig adapter for SVVM Studio 3D.

Public entry point: iy_rig(scene, obj, shape, frame, root, speech)

The module is intentionally free of top-level bpy imports: it is concatenated
with the other studio modules and executed inside Blender.  It reuses the
existing rig.py helpers (speech parsing, fps, shape-key clearing) when they are
present in the shared namespace.
"""

import base64
import json
import math
import struct


# ---------------------------------------------------------------------------
# Small utilities
# ---------------------------------------------------------------------------

class _IyrFrame(int):
    """int frame carrying optional host marker metadata (like iyahon._IyFrame)."""

    def __new__(cls, value, source=None):
        frame = int.__new__(cls, value)
        if source is not None:
            for attr in ("length", "markers", "fps"):
                if hasattr(source, attr):
                    setattr(frame, attr, getattr(source, attr))
        return frame


def _iyr_num(value, default=0.0):
    if isinstance(value, bool) or value is None:
        return float(default)
    try:
        value = float(value)
    except (TypeError, ValueError):
        return float(default)
    return value if math.isfinite(value) else float(default)


def _iyr_int(value, default=0):
    return int(round(_iyr_num(value, default)))


def _iyr_bool(value, default=False):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return value != 0
    if isinstance(value, str):
        text = value.strip().lower()
        if text in ("true", "1", "yes", "on"):
            return True
        if text in ("false", "0", "no", "off", ""):
            return False
    return bool(default)


def _iyr_clamp(value, low, high):
    return low if value < low else high if value > high else value


def _iyr_norm_key(key):
    return str(key).replace("_", "").replace("-", "").replace(" ", "").lower()


def _iyr_find_key(mapping, key):
    if not isinstance(mapping, dict):
        return None
    if key in mapping:
        return key
    target = _iyr_norm_key(key)
    for candidate in mapping:
        if _iyr_norm_key(candidate) == target:
            return candidate
    return None


def _iyr_raw(obj, key, default=None):
    if not isinstance(obj, dict):
        return default
    actual = _iyr_find_key(obj, key)
    return obj[actual] if actual is not None else default


def _iyr_get(obj, key, default, frame):
    actual = _iyr_find_key(obj, key)
    return iy_value(obj, actual, default, frame) if actual is not None else default


def _iyr_decode_bytes(value):
    if isinstance(value, str):
        try:
            return base64.b64decode(value)
        except Exception:
            return b""
    if isinstance(value, (bytes, bytearray)):
        return bytes(value)
    if isinstance(value, list):
        try:
            return bytes(int(v) & 0xFF for v in value)
        except Exception:
            return b""
    return b""


def _iyr_decode_gzip_json(raw, prefix):
    if not isinstance(raw, str):
        return None
    text = raw.strip()
    if not text.startswith(prefix):
        return None
    try:
        payload = base64.b64decode(text[len(prefix):], validate=True)
        return json.loads(_iymesh_gunzip(payload))
    except ValueError as exc:
        raise ValueError(f"{prefix} invalid compressed rig data: {exc}") from exc


# ---------------------------------------------------------------------------
# Quaternion / vector math (tuples; (x, y, z, w) quaternions)
# ---------------------------------------------------------------------------

def _iyr_q_norm(q):
    x, y, z, w = q
    n = math.sqrt(x * x + y * y + z * z + w * w)
    if n < 1e-8:
        return (0.0, 0.0, 0.0, 1.0)
    return (x / n, y / n, z / n, w / n)


def _iyr_q_identity():
    return (0.0, 0.0, 0.0, 1.0)


def _iyr_q_mul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    )


def _iyr_q_slerp(a, b, t):
    a = _iyr_q_norm(a)
    b = _iyr_q_norm(b)
    dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
    if dot < 0.0:
        b = (-b[0], -b[1], -b[2], -b[3])
        dot = -dot
    if dot > 0.9995:
        return _iyr_q_norm((
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ))
    theta = math.acos(_iyr_clamp(dot, -1.0, 1.0))
    sin_theta = math.sin(theta)
    if sin_theta < 1e-6:
        return a
    wa = math.sin((1.0 - t) * theta) / sin_theta
    wb = math.sin(t * theta) / sin_theta
    return _iyr_q_norm((
        a[0] * wa + b[0] * wb,
        a[1] * wa + b[1] * wb,
        a[2] * wa + b[2] * wb,
        a[3] * wa + b[3] * wb,
    ))


def _iyr_q_axis_angle(axis, angle):
    l = math.sqrt(axis[0] ** 2 + axis[1] ** 2 + axis[2] ** 2)
    if l < 1e-8 or abs(angle) < 1e-8:
        return _iyr_q_identity()
    s = math.sin(angle * 0.5) / l
    return (axis[0] * s, axis[1] * s, axis[2] * s, math.cos(angle * 0.5))


def _iyr_q_rotate(q, v):
    x, y, z, w = _iyr_q_norm(q)
    vx, vy, vz = v
    # v' = q * (v,0) * q^-1
    tx = 2.0 * (y * vz - z * vy)
    ty = 2.0 * (z * vx - x * vz)
    tz = 2.0 * (x * vy - y * vx)
    return (
        vx + w * tx + y * tz - z * ty,
        vy + w * ty + z * tx - x * tz,
        vz + w * tz + x * ty - y * tx,
    )


def _iyr_q_between(a, b):
    la = math.sqrt(a[0] ** 2 + a[1] ** 2 + a[2] ** 2)
    lb = math.sqrt(b[0] ** 2 + b[1] ** 2 + b[2] ** 2)
    if la < 1e-9 or lb < 1e-9:
        return _iyr_q_identity()
    ax, ay, az = a[0] / la, a[1] / la, a[2] / la
    bx, by, bz = b[0] / lb, b[1] / lb, b[2] / lb
    dot = _iyr_clamp(ax * bx + ay * by + az * bz, -1.0, 1.0)
    if dot > 0.999999:
        return _iyr_q_identity()
    if dot < -0.999999:
        ref = (0.0, 1.0, 0.0) if abs(ax) < 0.9 else (1.0, 0.0, 0.0)
        axis = (ay * ref[2] - az * ref[1], az * ref[0] - ax * ref[2], ax * ref[1] - ay * ref[0])
        return _iyr_q_axis_angle(axis, math.pi)
    axis = (ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx)
    return _iyr_q_axis_angle(axis, math.acos(dot))


def _iyr_q_euler_deg(deg):
    # Same order as BoneTrackEntry.EulerDegToQuat: Rz * Ry * Rx.
    x, y, z = (math.radians(_iyr_num(v)) for v in deg)
    qx = _iyr_q_axis_angle((1.0, 0.0, 0.0), x)
    qy = _iyr_q_axis_angle((0.0, 1.0, 0.0), y)
    qz = _iyr_q_axis_angle((0.0, 0.0, 1.0), z)
    return _iyr_q_norm(_iyr_q_mul(qz, _iyr_q_mul(qy, qx)))


def _iyr_model_vec(v):
    # Iyahon model local (+X right, +Y up, +Z front) -> Blender local (Z up).
    return (v[0], -v[2], v[1])


def _iyr_model_quat(q):
    x, y, z, w = q
    return _iyr_q_norm((x, -z, y, w))


def _iyr_slerp_delta(rot, weight):
    if weight >= 1.0 - 1e-6:
        return rot
    return _iyr_q_slerp(_iyr_q_identity(), rot, weight)


# ---------------------------------------------------------------------------
# Object traversal / shape keys
# ---------------------------------------------------------------------------

def _iyr_descendants(obj):
    result = []
    stack = [obj]
    while stack:
        cur = stack.pop(0)
        result.append(cur)
        stack.extend(list(cur.children))
    return result


def _iyr_meshes(obj):
    return [o for o in _iyr_descendants(obj) if o.type == "MESH"]


def _iyr_find_armature(obj):
    descendants = _iyr_descendants(obj)
    custom = [o for o in descendants if o.type == "ARMATURE" and o.get("iy_custom_rig")]
    if custom:
        return custom[0]
    for o in descendants:
        if o.type == "ARMATURE":
            return o
    return None


def _iyr_vertex_layout(meshes, source_count=None):
    """Return (meshes, offsets, counts) mapping Iyahon source vertex order."""
    counts = [len(m.data.vertices) for m in meshes]
    if not meshes:
        return [], [], []
    if len(meshes) == 1:
        return meshes, [0], counts
    if source_count is not None:
        for m, c in zip(meshes, counts):
            if c == source_count:
                return [m], [0], [c]
        if sum(counts) == source_count:
            offsets = []
            total = 0
            for c in counts:
                offsets.append(total)
                total += c
            return meshes, offsets, counts
    offsets = []
    total = 0
    for c in counts:
        offsets.append(total)
        total += c
    return meshes, offsets, counts


def _iyr_locate_vertex(index, layout):
    meshes, offsets, counts = layout
    for mesh_obj, off, count in zip(meshes, offsets, counts):
        if off <= index < off + count:
            return mesh_obj, index - off
    return None, None


def _iyr_shape_key_names(meshes):
    names = []
    seen = set()
    for mesh_obj in meshes:
        keys = mesh_obj.data.shape_keys
        if keys is None:
            continue
        for block in keys.key_blocks:
            if block.name not in seen:
                seen.add(block.name)
                names.append(block.name)
    return names


def _iyr_find_block(meshes, name):
    for mesh_obj in meshes:
        keys = mesh_obj.data.shape_keys
        if keys is None:
            continue
        block = keys.key_blocks.get(name)
        if block is not None:
            return mesh_obj, block
    lower = name.lower()
    for mesh_obj in meshes:
        keys = mesh_obj.data.shape_keys
        if keys is None:
            continue
        for block in keys.key_blocks:
            if block.name.lower() == lower:
                return mesh_obj, block
    return None, None


def _iyr_resolve_shape_name(available, candidates):
    # Source ResolveFirstKey: candidate priority first, then available order (case-insensitive).
    for cand in candidates:
        cl = cand.lower()
        for name in available:
            if name.lower() == cl:
                return name
    return None


def _iyr_ensure_basis(mesh_obj):
    if mesh_obj.data.shape_keys is None:
        mesh_obj.shape_key_add(name="Basis", from_mix=False)
    return mesh_obj.data.shape_keys.key_blocks[0]


def _iyr_ensure_shape_block(mesh_obj, name):
    _iyr_ensure_basis(mesh_obj)
    keys = mesh_obj.data.shape_keys
    block = keys.key_blocks.get(name)
    if block is not None:
        return block
    lower = name.lower()
    for existing in keys.key_blocks:
        if existing.name.lower() == lower:
            return existing
    return mesh_obj.shape_key_add(name=name, from_mix=False)


def _iyr_apply_custom_shape_keys(meshes, raw):
    data = _iyr_decode_gzip_json(raw, "ISK1:")
    if not isinstance(data, dict):
        return
    entries = data.get("k")
    if not isinstance(entries, list):
        return
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        name = entry.get("n")
        if not isinstance(name, str) or not name:
            continue
        vc = _iyr_int(entry.get("vc", 0), 0)
        idx_bytes = _iyr_decode_bytes(entry.get("i"))
        pos_bytes = _iyr_decode_bytes(entry.get("p"))
        count = min(len(idx_bytes) // 4, len(pos_bytes) // 12)
        if count <= 0:
            continue
        try:
            indices = struct.unpack("<%di" % count, idx_bytes[:count * 4])
            floats = struct.unpack("<%df" % (count * 3), pos_bytes[:count * 12])
        except struct.error:
            continue
        layout = _iyr_vertex_layout(meshes, vc or None)
        # collect deltas per mesh vertex
        per_mesh = {}
        for k in range(count):
            src_idx = indices[k]
            if src_idx < 0:
                continue
            mesh_obj, vi = _iyr_locate_vertex(src_idx, layout)
            if mesh_obj is None:
                continue
            delta = _iyr_model_vec((floats[k * 3], floats[k * 3 + 1], floats[k * 3 + 2]))
            per_mesh.setdefault(mesh_obj, []).append((vi, delta))
        for mesh_obj, items in per_mesh.items():
            block = _iyr_ensure_shape_block(mesh_obj, name)
            basis = _iyr_ensure_basis(mesh_obj)
            n_verts = len(mesh_obj.data.vertices)
            for vi, delta in items:
                if 0 <= vi < n_verts and vi < len(block.data):
                    base = basis.data[vi].co
                    block.data[vi].co = (
                        base[0] + delta[0],
                        base[1] + delta[1],
                        base[2] + delta[2],
                    )


# ---------------------------------------------------------------------------
# Custom rig / weights / IK
# ---------------------------------------------------------------------------

def _iyr_parse_irg(raw):
    data = _iyr_decode_gzip_json(raw, "IRG1:")
    if not isinstance(data, dict):
        return None
    bones = []
    for entry in data.get("b") or []:
        if not isinstance(entry, dict):
            continue
        name = entry.get("n")
        if not isinstance(name, str) or not name:
            continue
        h = entry.get("h") or [0.0, 0.0, 0.0]
        t = entry.get("t") or [0.0, 0.0, 0.0]
        bones.append({
            "name": name,
            "parent": entry.get("p") if isinstance(entry.get("p"), str) else None,
            "head": (_iyr_num(h[0] if len(h) > 0 else 0.0),
                     _iyr_num(h[1] if len(h) > 1 else 0.0),
                     _iyr_num(h[2] if len(h) > 2 else 0.0)),
            "tail": (_iyr_num(t[0] if len(t) > 0 else 0.0),
                     _iyr_num(t[1] if len(t) > 1 else 0.0),
                     _iyr_num(t[2] if len(t) > 2 else 0.0)),
            "humanoid": _iyr_int(entry.get("hid", 0), 0),
            "movable": _iyr_bool(entry.get("mv", False), False),
            "visible": _iyr_bool(entry.get("vis", True), True),
        })
    weights = None
    if data.get("cw") and _iyr_int(data.get("wc", 0), 0) > 0:
        wc = _iyr_int(data.get("wc", 0), 0)
        wb = _iyr_decode_bytes(data.get("wb"))
        ww = _iyr_decode_bytes(data.get("ww"))
        if len(wb) >= wc * 8 and len(ww) >= wc * 4:
            bone_ids = struct.unpack("<%dH" % (wc * 4), wb[:wc * 8])
            weight_bytes = ww[:wc * 4]
            weights = []
            for i in range(wc):
                o = i * 4
                entries = []
                for k in range(4):
                    w = weight_bytes[o + k] / 255.0
                    if w > 1e-6:
                        entries.append((bone_ids[o + k], w))
                total = sum(w for _, w in entries)
                if total > 1e-6 and (len(entries) > 1 or total > 1.001):
                    entries = [(b, w / total) for b, w in entries]
                weights.append(entries)
    iks = []
    for entry in data.get("ik") or []:
        if not isinstance(entry, dict):
            continue
        name = entry.get("n")
        if not isinstance(name, str) or not name:
            continue
        po = entry.get("po") or [0.0, 0.0, 1.0]
        iks.append({
            "name": name,
            "enabled": _iyr_bool(entry.get("en", True), True),
            "root": entry.get("r") or "",
            "mid": entry.get("m") or "",
            "tip": entry.get("t") or "",
            "weight": _iyr_clamp(_iyr_num(entry.get("w", 1.0), 1.0), 0.0, 1.0),
            "pole": (_iyr_num(po[0] if len(po) > 0 else 0.0),
                     _iyr_num(po[1] if len(po) > 1 else 0.0),
                     _iyr_num(po[2] if len(po) > 2 else 1.0)),
            "use_pole": _iyr_bool(entry.get("up", True), True),
        })
    return {
        "has_skeleton": _iyr_bool(data.get("cs", False), False) and bool(bones),
        "bones": bones,
        "has_weights": _iyr_bool(data.get("cw", False), False),
        "weights": weights,
        "iks": iks,
    }


def _iyr_axis_parent(obj, meshes):
    for child in obj.children:
        if child.type == "EMPTY" and child.name.endswith("_axis"):
            return child
    if meshes and meshes[0].parent is not None:
        return meshes[0].parent
    return obj


def _iyr_nearest_bone_weights(meshes, bones):
    """Simple fallback skinning when a custom skeleton has no painted weights."""
    if not bones:
        return {}
    mapped = []
    for b in bones:
        h = _iyr_model_vec(b["head"])
        t = _iyr_model_vec(b["tail"])
        mapped.append((b["name"], h, t))
    result = {}
    for mesh_obj in meshes:
        for vert in mesh_obj.data.vertices:
            # Blender mesh local -> Iyahon model local
            p = (vert.co.x, vert.co.z, -vert.co.y)
            best_name = mapped[0][0]
            best_d = 1e30
            for name, h, t in mapped:
                ab = (t[0] - h[0], t[1] - h[1], t[2] - h[2])
                ap = (p[0] - h[0], p[1] - h[1], p[2] - h[2])
                denom = ab[0] ** 2 + ab[1] ** 2 + ab[2] ** 2
                u = 0.0 if denom < 1e-12 else _iyr_clamp(
                    (ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / denom, 0.0, 1.0)
                q = (h[0] + ab[0] * u, h[1] + ab[1] * u, h[2] + ab[2] * u)
                d = (p[0] - q[0]) ** 2 + (p[1] - q[1]) ** 2 + (p[2] - q[2]) ** 2
                if d < best_d:
                    best_d = d
                    best_name = name
            result.setdefault((mesh_obj.name, vert.index), [(best_name, 1.0)])
    return result


def _iyr_build_custom_armature(scene, obj, meshes, rig_data):
    import bpy
    from mathutils import Matrix

    parent = _iyr_axis_parent(obj, meshes)
    arm_name = f"{obj.name}_IyahonRig"
    old = bpy.data.objects.get(arm_name)
    if old is not None:
        bpy.data.objects.remove(old, do_unlink=True)
    arm_data = bpy.data.armatures.new(arm_name)
    arm = bpy.data.objects.new(arm_name, arm_data)
    scene.collection.objects.link(arm)
    arm.parent = parent
    arm.matrix_parent_inverse = Matrix.Identity(4)
    arm.location = (0.0, 0.0, 0.0)
    arm.rotation_euler = (0.0, 0.0, 0.0)
    arm.scale = (1.0, 1.0, 1.0)
    arm["iy_custom_rig"] = True

    bones = rig_data["bones"]
    bone_names = {b["name"] for b in bones}
    prev_active = bpy.context.view_layer.objects.active
    try:
        bpy.context.view_layer.objects.active = arm
        arm.select_set(True)
        bpy.ops.object.mode_set(mode="EDIT")
        edit_bones = {}
        for b in bones:
            eb = arm_data.edit_bones.new(b["name"])
            h = _iyr_model_vec(b["head"])
            t = _iyr_model_vec(b["tail"])
            eb.head = h
            if (t[0] - h[0]) ** 2 + (t[1] - h[1]) ** 2 + (t[2] - h[2]) ** 2 < 1e-10:
                t = (h[0], h[1], h[2] + 0.1)
            eb.tail = t
            eb.roll = 0.0
            eb.use_connect = False
            eb.use_deform = True
            edit_bones[b["name"]] = eb
        for b in bones:
            p = b["parent"]
            if p and p != b["name"] and p in edit_bones:
                edit_bones[b["name"]].parent = edit_bones[p]
        bpy.ops.object.mode_set(mode="OBJECT")
    finally:
        try:
            bpy.ops.object.mode_set(mode="OBJECT")
        except Exception:
            pass
        if prev_active is not None:
            try:
                bpy.context.view_layer.objects.active = prev_active
            except Exception:
                pass

    bone_order = [b["name"] for b in bones]
    weights = rig_data.get("weights") if rig_data.get("has_weights") else None
    layout = _iyr_vertex_layout(meshes, len(weights) if weights else None)
    for mesh_obj in meshes:
        # Keep mesh world transform but parent it alongside the replacement rig.
        mw = mesh_obj.matrix_world.copy()
        mesh_obj.parent = parent
        mesh_obj.matrix_parent_inverse = parent.matrix_world.inverted() if parent is not None else Matrix.Identity(4)
        mesh_obj.matrix_world = mw
        mesh_obj.vertex_groups.clear()
        for name in bone_order:
            mesh_obj.vertex_groups.new(name=name)
        for mod in list(mesh_obj.modifiers):
            if mod.type == "ARMATURE":
                mesh_obj.modifiers.remove(mod)
        mod = mesh_obj.modifiers.new(name="IyahonArmature", type="ARMATURE")
        mod.object = arm

    if weights:
        for src_idx, entries in enumerate(weights):
            if not entries:
                continue
            mesh_obj, vi = _iyr_locate_vertex(src_idx, layout)
            if mesh_obj is None:
                continue
            for bone_idx, w in entries:
                if 0 <= bone_idx < len(bone_order):
                    vg = mesh_obj.vertex_groups.get(bone_order[bone_idx])
                    if vg is not None:
                        vg.add([vi], float(w), "REPLACE")
    else:
        auto = _iyr_nearest_bone_weights(meshes, bones)
        for (mesh_name, vi), entries in auto.items():
            mesh_obj = bpy.data.objects.get(mesh_name)
            if mesh_obj is None:
                continue
            for bone_name, w in entries:
                vg = mesh_obj.vertex_groups.get(bone_name)
                if vg is not None:
                    vg.add([vi], float(w), "REPLACE")
    return arm


def _iyr_apply_weights_to_base_armature(meshes, arm, rig_data):
    if not meshes or arm is None:
        return
    bone_order = [b.name for b in arm.data.bones]
    weights = rig_data.get("weights") if rig_data.get("has_weights") else None
    if not weights:
        return
    layout = _iyr_vertex_layout(meshes, len(weights))
    for mesh_obj in meshes:
        mesh_obj.vertex_groups.clear()
        for name in bone_order:
            mesh_obj.vertex_groups.new(name=name)
        if not any(m.type == "ARMATURE" and m.object == arm for m in mesh_obj.modifiers):
            mod = mesh_obj.modifiers.new(name="IyahonArmature", type="ARMATURE")
            mod.object = arm
    for src_idx, entries in enumerate(weights):
        if not entries:
            continue
        mesh_obj, vi = _iyr_locate_vertex(src_idx, layout)
        if mesh_obj is None:
            continue
        for bone_idx, w in entries:
            if 0 <= bone_idx < len(bone_order):
                vg = mesh_obj.vertex_groups.get(bone_order[bone_idx])
                if vg is not None:
                    vg.add([vi], float(w), "REPLACE")


def _iyr_setup_ik(scene, arm, rig_data):
    """Create Blender IK targets/constraints for enabled custom two-bone IK chains."""
    if arm is None or not rig_data:
        return {}
    import bpy
    from mathutils import Matrix

    result = {}
    for ik in rig_data.get("iks") or []:
        if not ik["enabled"] or ik["weight"] <= 1e-4:
            continue
        mid_pb = arm.pose.bones.get(ik["mid"])
        tip_bone = arm.data.bones.get(ik["tip"])
        if mid_pb is None or tip_bone is None:
            continue
        target_name = f"{arm.name}_IK_{ik['name']}"
        old = bpy.data.objects.get(target_name)
        if old is not None:
            bpy.data.objects.remove(old, do_unlink=True)
        target = bpy.data.objects.new(target_name, None)
        target.empty_display_type = "SPHERE"
        target.empty_display_size = 0.05
        scene.collection.objects.link(target)
        # Parent to the armature so the target follows model transform animation.
        target.parent = arm
        target.matrix_parent_inverse = Matrix.Identity(4)
        target.location = tip_bone.head_local.copy()
        rest_world = arm.matrix_world @ tip_bone.head_local
        con = mid_pb.constraints.get("SVVM_IY_IK")
        if con is not None and con.type != "IK":
            mid_pb.constraints.remove(con)
            con = None
        if con is None:
            con = mid_pb.constraints.new("IK")
            con.name = "SVVM_IY_IK"
        con.target = target
        con.chain_count = 2
        con.use_stretch = False
        con.iterations = 40
        con.influence = 0.0  # source only runs IK when its "[IK] name" track is keyed
        result[ik["name"]] = {
            "spec": ik,
            "target": target,
            "constraint": con,
            "rest_world": tuple(rest_world),
            "tip_bone": ik["tip"],
            "mid_bone": ik["mid"],
        }
    return result


# ---------------------------------------------------------------------------
# VMD parser / evaluator
# ---------------------------------------------------------------------------

_IYR_VMD_CACHE = {}


def _iyr_decode_name(raw):
    raw = raw.split(b"\x00", 1)[0]
    for enc in ("cp932", "shift_jis", "utf-8"):
        try:
            return raw.decode(enc).strip()
        except Exception:
            continue
    return raw.decode("latin-1", errors="ignore").strip()


def _iyr_parse_vmd(path):
    import os
    if not path or not os.path.isfile(path):
        return None
    try:
        st = os.stat(path)
        key = (path, st.st_mtime_ns, st.st_size)
        cached = _IYR_VMD_CACHE.get(key)
        if cached is not None:
            return cached
    except OSError:
        key = None
    try:
        with open(path, "rb") as handle:
            data = handle.read()
    except OSError:
        return None
    if len(data) < 44:
        return None
    header = data[:30].decode("ascii", errors="ignore").rstrip("\x00 ")
    if header.startswith("Vocaloid Motion Data 0002"):
        name_len = 20
    elif header.startswith("Vocaloid Motion Data file"):
        name_len = 10
    else:
        return None
    pos = 30 + name_len
    if pos + 4 > len(data):
        return None
    model_name = _iyr_decode_name(data[30:pos])
    max_frame = 0
    try:
        bone_count = struct.unpack_from("<I", data, pos)[0]
        pos += 4
        bone_dict = {}
        for _ in range(bone_count):
            if pos + 111 > len(data):
                break
            name = _iyr_decode_name(data[pos:pos + 15])
            frame = struct.unpack_from("<I", data, pos + 15)[0]
            px, py, pz = struct.unpack_from("<3f", data, pos + 19)
            rx, ry, rz, rw = struct.unpack_from("<4f", data, pos + 31)
            interp = data[pos + 47:pos + 111]
            pos += 111
            if not name:
                continue
            q = _iyr_q_norm((rx, ry, rz, rw)) if (rx * rx + ry * ry + rz * rz + rw * rw) > 1e-8 else _iyr_q_identity()
            kf = (
                frame, (px, py, pz), q,
                (interp[0], interp[4], interp[8], interp[12]),
                (interp[1], interp[5], interp[9], interp[13]),
                (interp[2], interp[6], interp[10], interp[14]),
                (interp[3], interp[7], interp[11], interp[15]),
            )
            bone_dict.setdefault(name, []).append(kf)
            if frame > max_frame:
                max_frame = frame
        morph_dict = {}
        if pos + 4 <= len(data):
            morph_count = struct.unpack_from("<I", data, pos)[0]
            pos += 4
            for _ in range(morph_count):
                if pos + 23 > len(data):
                    break
                name = _iyr_decode_name(data[pos:pos + 15])
                frame = struct.unpack_from("<I", data, pos + 15)[0]
                weight = struct.unpack_from("<f", data, pos + 19)[0]
                pos += 23
                if not name:
                    continue
                morph_dict.setdefault(name, []).append((frame, weight))
                if frame > max_frame:
                    max_frame = frame
    except struct.error:
        return None
    bone_tracks = {}
    for name, keys in bone_dict.items():
        keys.sort(key=lambda k: k[0])
        bone_tracks[name] = keys
    morph_tracks = {}
    for name, keys in morph_dict.items():
        keys.sort(key=lambda k: k[0])
        morph_tracks[name] = keys
    clip = {
        "model_name": model_name,
        "max_frame": max_frame,
        "bone_tracks": bone_tracks,
        "morph_tracks": morph_tracks,
    }
    if key is not None:
        _IYR_VMD_CACHE[key] = clip
    return clip


def _iyr_bezier_eval(s, p1, p2):
    u = 1.0 - s
    return 3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s


def _iyr_solve_bezier_y(t, x1, y1, x2, y2):
    if abs(x1 - y1) < 1e-4 and abs(x2 - y2) < 1e-4:
        return t
    x = t
    low, high = 0.0, 1.0
    s = t
    for _ in range(8):
        bx = _iyr_bezier_eval(s, x1, x2) - x
        if abs(bx) < 1e-4:
            break
        if bx < 0.0:
            low = s
        else:
            high = s
        s = (low + high) * 0.5
    return _iyr_bezier_eval(s, y1, y2)


def _iyr_sample_vmd_bone(keys, frame):
    if not keys:
        return (0.0, 0.0, 0.0), _iyr_q_identity()
    if len(keys) == 1 or frame <= keys[0][0]:
        return keys[0][1], keys[0][2]
    if frame >= keys[-1][0]:
        return keys[-1][1], keys[-1][2]
    lo, hi = 0, len(keys) - 1
    while lo + 1 < hi:
        mid = (lo + hi) >> 1
        if keys[mid][0] <= frame:
            lo = mid
        else:
            hi = mid
    k0, k1 = keys[lo], keys[hi]
    span = max(1e-5, float(k1[0] - k0[0]))
    t = _iyr_clamp((frame - k0[0]) / span, 0.0, 1.0)
    tx = _iyr_solve_bezier_y(t, k1[3][0] / 127.0, k1[3][1] / 127.0, k1[3][2] / 127.0, k1[3][3] / 127.0)
    ty = _iyr_solve_bezier_y(t, k1[4][0] / 127.0, k1[4][1] / 127.0, k1[4][2] / 127.0, k1[4][3] / 127.0)
    tz = _iyr_solve_bezier_y(t, k1[5][0] / 127.0, k1[5][1] / 127.0, k1[5][2] / 127.0, k1[5][3] / 127.0)
    tr = _iyr_solve_bezier_y(t, k1[6][0] / 127.0, k1[6][1] / 127.0, k1[6][2] / 127.0, k1[6][3] / 127.0)
    p0, p1 = k0[1], k1[1]
    pos = (p0[0] + (p1[0] - p0[0]) * tx,
           p0[1] + (p1[1] - p0[1]) * ty,
           p0[2] + (p1[2] - p0[2]) * tz)
    return pos, _iyr_q_slerp(k0[2], k1[2], tr)


def _iyr_sample_vmd_morph(keys, frame):
    if not keys:
        return 0.0
    if len(keys) == 1 or frame <= keys[0][0]:
        return keys[0][1]
    if frame >= keys[-1][0]:
        return keys[-1][1]
    lo, hi = 0, len(keys) - 1
    while lo + 1 < hi:
        mid = (lo + hi) >> 1
        if keys[mid][0] <= frame:
            lo = mid
        else:
            hi = mid
    k0, k1 = keys[lo], keys[hi]
    span = max(1e-5, float(k1[0] - k0[0]))
    t = _iyr_clamp((frame - k0[0]) / span, 0.0, 1.0)
    return k0[1] + (k1[1] - k0[1]) * t


# Humanoid bone alias classification (condensed from SkeletonData.ClassifyHumanoidBone).
_IYR_MMD_HUMANOID = {
    "全ての親": "root", "センター": "hips", "下半身": "hips",
    "上半身": "spine", "上半身2": "chest", "上半身3": "upperchest",
    "首": "neck", "頭": "head", "左目": "lefteye", "右目": "righteye",
    "左肩": "leftshoulder", "左腕": "leftupperarm", "左ひじ": "leftlowerarm", "左手首": "lefthand",
    "右肩": "rightshoulder", "右腕": "rightupperarm", "右ひじ": "rightlowerarm", "右手首": "righthand",
    "左足": "leftupperleg", "左ひざ": "leftlowerleg", "左足首": "leftfoot", "左つま先": "lefttoe",
    "右足": "rightupperleg", "右ひざ": "rightlowerleg", "右足首": "rightfoot", "右つま先": "righttoe",
    "左親指０": "leftthumb1", "左親指1": "leftthumb1", "左親指１": "leftthumb2", "左親指2": "leftthumb2",
    "左親指２": "leftthumb3", "左親指3": "leftthumb3",
    "左人指１": "leftindex1", "左人指２": "leftindex2", "左人指３": "leftindex3",
    "左中指１": "leftmiddle1", "左中指２": "leftmiddle2", "左中指３": "leftmiddle3",
    "左薬指１": "leftring1", "左薬指２": "leftring2", "左薬指３": "leftring3",
    "左小指１": "leftlittle1", "左小指２": "leftlittle2", "左小指３": "leftlittle3",
    "右親指０": "rightthumb1", "右親指1": "rightthumb1", "右親指１": "rightthumb2", "右親指2": "rightthumb2",
    "右親指２": "rightthumb3", "右親指3": "rightthumb3",
    "右人指１": "rightindex1", "右人指２": "rightindex2", "右人指３": "rightindex3",
    "右中指１": "rightmiddle1", "右中指２": "rightmiddle2", "右中指３": "rightmiddle3",
    "右薬指１": "rightring1", "右薬指２": "rightring2", "右薬指３": "rightring3",
    "右小指１": "rightlittle1", "右小指２": "rightlittle2", "右小指３": "rightlittle3",
}


def _iyr_humanoid_id(name):
    if not isinstance(name, str) or not name.strip():
        return None
    s = name.strip()
    if s in _IYR_MMD_HUMANOID:
        return _IYR_MMD_HUMANOID[s]
    l = s.lower()
    if l.startswith("mixamorig:"):
        l = l[len("mixamorig:"):]
    l = l.replace(" ", "").replace("-", "_").replace(".", "_")
    simple = {
        "root": "root", "hips": "hips", "pelvis": "hips", "spine": "spine",
        "chest": "chest", "upperchest": "upperchest", "upper_chest": "upperchest",
        "neck": "neck", "head": "head",
    }
    if l in simple:
        return simple[l]
    is_left = l.endswith("_l") or l.endswith(".l") or l.startswith("left") or l.startswith("l_")
    is_right = l.endswith("_r") or l.endswith(".r") or l.startswith("right") or l.startswith("r_")
    if not is_left and not is_right:
        return None
    side = "left" if is_left else "right"
    core = l
    for prefix in ("left_", "right_", "left", "right", "l_", "r_"):
        if core.startswith(prefix):
            core = core[len(prefix):]
            break
    if core.endswith("_l") or core.endswith("_r"):
        core = core[:-2]
    core = core.replace("_", "")
    table = {
        "eye": "eye", "shoulder": "shoulder", "clavicle": "shoulder",
        "upperarm": "upperarm", "arm": "upperarm",
        "lowerarm": "lowerarm", "forearm": "lowerarm", "elbow": "lowerarm",
        "hand": "hand", "wrist": "hand",
        "upperleg": "upperleg", "upleg": "upperleg", "thigh": "upperleg",
        "lowerleg": "lowerleg", "leg": "lowerleg", "calf": "lowerleg", "shin": "lowerleg", "knee": "lowerleg",
        "foot": "foot", "ankle": "foot", "toe": "toe", "toes": "toe", "toebase": "toe",
        "thumb1": "thumb1", "thumbproximal": "thumb1", "thumb01": "thumb1",
        "thumb2": "thumb2", "thumbintermediate": "thumb2", "thumb02": "thumb2",
        "thumb3": "thumb3", "thumbdistal": "thumb3", "thumb03": "thumb3",
        "index1": "index1", "indexproximal": "index1", "index01": "index1",
        "index2": "index2", "indexintermediate": "index2", "index02": "index2",
        "index3": "index3", "indexdistal": "index3", "index03": "index3",
        "middle1": "middle1", "middleproximal": "middle1", "middle01": "middle1",
        "middle2": "middle2", "middleintermediate": "middle2", "middle02": "middle2",
        "middle3": "middle3", "middledistal": "middle3", "middle03": "middle3",
        "ring1": "ring1", "ringproximal": "ring1", "ring01": "ring1",
        "ring2": "ring2", "ringintermediate": "ring2", "ring02": "ring2",
        "ring3": "ring3", "ringdistal": "ring3", "ring03": "ring3",
        "little1": "little1", "pinky1": "little1", "littleproximal": "little1", "little01": "little1",
        "little2": "little2", "pinky2": "little2", "littleintermediate": "little2", "little02": "little2",
        "little3": "little3", "pinky3": "little3", "littledistal": "little3", "little03": "little3",
    }
    part = table.get(core)
    return side + part if part else None


def _iyr_armature_bone_map(arm):
    if arm is None:
        return {}, {}
    exact = {b.name: b.name for b in arm.data.bones}
    lower = {b.name.lower(): b.name for b in arm.data.bones}
    humanoid = {}
    for b in arm.data.bones:
        hid = _iyr_humanoid_id(b.name)
        if hid and hid not in humanoid:
            humanoid[hid] = b.name
    return exact, lower, humanoid


def _iyr_map_vmd_bone(name, exact, lower, humanoid):
    if name in exact:
        return exact[name]
    if name.lower() in lower:
        return lower[name.lower()]
    hid = _iyr_humanoid_id(name)
    if hid and hid in humanoid:
        return humanoid[hid]
    return None


def _iyr_vmd_frame(shape, clip, local_frame, fps):
    if clip is None:
        return None
    speed = _iyr_num(_iyr_get(shape, "VmdSpeed", 1.0, local_frame), 1.0)
    offset = _iyr_num(_iyr_get(shape, "VmdOffsetFrame", 0.0, local_frame), 0.0)
    loop = _iyr_bool(_iyr_raw(shape, "VmdLoop", False), False)
    sec = float(local_frame) / fps if fps > 0 else 0.0
    f30 = sec * 30.0 * speed + offset
    max_frame = float(clip.get("max_frame", 0))
    if loop and max_frame > 0.0:
        f30 = f30 % max_frame
        if f30 < 0.0:
            f30 += max_frame
    else:
        f30 = _iyr_clamp(f30, 0.0, max_frame)
    return f30


# ---------------------------------------------------------------------------
# Auto expression evaluation (blink / lip sync) and VMD morph resolution
# ---------------------------------------------------------------------------

_IYR_KEYS_A = ["あ", "vrc.v_aa", "aa", "A", "Fcl_MTH_A", "MTH_A", "あ２"]
_IYR_KEYS_I = ["い", "vrc.v_ih", "ih", "I", "Fcl_MTH_I", "MTH_I"]
_IYR_KEYS_U = ["う", "vrc.v_ou", "ou", "u", "U", "Fcl_MTH_U", "MTH_U"]
_IYR_KEYS_E = ["え", "vrc.v_e", "ee", "e", "E", "Fcl_MTH_E", "MTH_E"]
_IYR_KEYS_O = ["お", "vrc.v_oh", "oh", "o", "O", "Fcl_MTH_O", "MTH_O"]
_IYR_KEYS_BLINK = ["まばたき", "blink", "Blink", "Fcl_EYE_Close", "EYE_Close", "eyes_close"]
_IYR_KEYS_BLINK_L = ["ウィンク", "ウィンク左", "blinkLeft", "Fcl_EYE_Close_L", "wink_l", "Wink"]
_IYR_KEYS_BLINK_R = ["ウィンク右", "blinkRight", "Fcl_EYE_Close_R", "wink_r"]


def _iyr_hash_cycle(index, seed):
    x = (index * 747796405 + seed * 2891336453 + 277803737) & 0xFFFFFFFF
    shift = (x >> 28) + 4
    x = ((((x >> shift) ^ x) * 277803737) & 0xFFFFFFFF)
    return ((x >> 22) ^ x) & 0xFFFFFFFF


def _iyr_eval_single_blink(dt):
    close_dur = 0.070
    hold_dur = 0.025
    open_dur = 0.110
    if dt < 0.0 or dt > close_dur + hold_dur + open_dur:
        return 0.0
    if dt < close_dur:
        u = dt / close_dur
        return u * u * (3.0 - 2.0 * u)
    if dt < close_dur + hold_dur:
        return 1.0
    v = _iyr_clamp(1.0 - (dt - close_dur - hold_dur) / open_dur, 0.0, 1.0)
    return v * v * (3.0 - 2.0 * v)


def _iyr_eval_auto_blink(scene_frame, fps, interval_sec, seed=0):
    safe_fps = _iyr_clamp(fps, 1.0, 240.0)
    base_int = _iyr_clamp(interval_sec, 1.0, 12.0)
    t = max(0.0, float(scene_frame) / safe_fps)
    cycle_start = 0.0
    for ci in range(50000):
        h = _iyr_hash_cycle(ci, seed)
        jitter = 0.65 + (h & 0xFFFF) / 65535.0 * 0.70
        gap = base_int * jitter
        blink_start = cycle_start + gap
        double_blink = ((h >> 16) & 0xFF) < 38
        w = _iyr_eval_single_blink(t - blink_start)
        if w > 0.0:
            return w
        next_cycle_start = blink_start + 0.21
        if double_blink:
            second_start = blink_start + 0.26
            w2 = _iyr_eval_single_blink(t - second_start)
            if w2 > 0.0:
                return w2
            next_cycle_start = second_start + 0.21
        if t < next_cycle_start:
            return 0.0
        cycle_start = next_cycle_start
    return 0.0


def _iyr_classify_vowel(ch):
    if "\u30a1" <= ch <= "\u30f6":
        ch = chr(ord(ch) - 0x60)
    if ch in "あぁかがさざただなはばぱまやゃらわゎ":
        return "A"
    if ch in "いぃきぎしじちぢにひびぴみりゐ":
        return "I"
    if ch in "うぅくぐすずつづぬふぶぷむゆゅるゔ":
        return "U"
    if ch in "えぇけげせぜてでねへべぺめれゑ":
        return "E"
    if ch in "おぉこごそぞとどのほぼぽもよょろを":
        return "O"
    return None


def _iyr_lipsync_mode(value):
    if isinstance(value, str):
        text = value.strip().lower()
        if text in ("", "off", "none", "0", "なし"):
            return 0
        if "auto" in text:
            return 1
        if "voice" in text:
            return 2
        if "timeline" in text or "audio" in text:
            return 3
        try:
            return int(text)
        except ValueError:
            return 0
    return _iyr_int(value, 0)


def _iyr_lip_vowels(scene_frame, speech, character_filter, mode, gain, fps):
    if gain <= 1e-4 or mode == 0:
        return {}
    filter_text = (character_filter or "").strip().casefold()
    level = 0.
    for cue in speech:
        offset = scene_frame - cue['start']
        duration = cue['duration']
        if not 0 <= offset < duration:
            continue
        samples = cue.get('levels')
        if mode in (1,3) and samples and offset < len(samples):
            level = max(level, samples[offset])
        text = cue.get('reading')
        if mode == 3 or not text or filter_text not in cue.get('character','').casefold():
            continue
        pos = offset / duration * len(text)
        vowel = _iyr_classify_vowel(text[int(pos)])
        if vowel:
            weight = min(1., 1.15 * math.sin((pos % 1) * math.pi))
            if weight > 1e-4:
                return {vowel: min(1., gain * weight)}
    return {'A': min(1., gain * (level-.02)/.35)} if level > .02 else {}


_IYR_VMD_MORPH_ALIASES = {
    "あ": ["vrc.v_aa", "aa", "a", "Fcl_MTH_A", "MTH_A"],
    "い": ["vrc.v_ih", "ih", "i", "Fcl_MTH_I", "MTH_I"],
    "う": ["vrc.v_ou", "ou", "u", "Fcl_MTH_U", "MTH_U"],
    "え": ["vrc.v_e", "ee", "e", "Fcl_MTH_E", "MTH_E"],
    "お": ["vrc.v_oh", "oh", "o", "Fcl_MTH_O", "MTH_O"],
    "まばたき": ["blink", "Fcl_EYE_Close", "EYE_Close", "Blink"],
    "ウィンク": ["blinkLeft", "Fcl_EYE_Close_L", "wink_l", "Wink"],
    "ウィンク右": ["blinkRight", "Fcl_EYE_Close_R", "wink_r"],
    "笑い": ["happy", "joy", "smile", "Fcl_ALL_Joy", "Fcl_EYE_Joy"],
    "怒り": ["angry", "anger", "Fcl_ALL_Angry", "Fcl_BRW_Angry"],
    "困る": ["sad", "sorrow", "Fcl_ALL_Sorrow", "Fcl_BRW_Sorrow"],
    "びっくり": ["surprised", "surprise", "Fcl_ALL_Surprised"],
}


def _iyr_resolve_morph_name(name, available):
    for existing in available:
        if existing == name:
            return existing
    for existing in available:
        if existing.lower() == name.lower():
            return existing
    for cand in _IYR_VMD_MORPH_ALIASES.get(name, ()):
        for existing in available:
            if existing.lower() == cand.lower():
                return existing
    return None


def _iyr_eval_shape_weights(shape, available, local_frame, scene_frame, fps, speech, clip, vmd_frame):
    """Return dict resolved shape key name -> summed weight, mirroring source priority."""
    manual_names = set()
    weights = {}

    def add(name, w):
        if not name or not math.isfinite(w) or abs(w) <= 1e-4:
            return
        resolved = _iyr_find_key_name(available, name) or name
        weights[resolved] = weights.get(resolved, 0.0) + w

    # 1. Manual ShapeKeys sliders (percentage)
    entries = _iyr_raw(shape, "ShapeKeys", [])
    if isinstance(entries, str):
        try:
            entries = json.loads(entries)
        except Exception:
            entries = []
    if isinstance(entries, list):
        for entry in entries:
            if not isinstance(entry, dict):
                continue
            if not _iyr_bool(_iyr_raw(entry, "IsEnabled", True), True):
                continue
            key_name = _iyr_raw(entry, "KeyName", "")
            if not isinstance(key_name, str) or not key_name:
                continue
            weight = _iyr_num(_iyr_get(entry, "Weight", 0.0, local_frame), 0.0) / 100.0
            manual_names.add(key_name.lower())
            if abs(weight) > 1e-4:
                add(key_name, weight)

    # 2. VMD morph tracks (do not override manual sliders)
    if clip is not None and vmd_frame is not None:
        apply_morphs = _iyr_bool(_iyr_raw(shape, "VmdApplyMorphs", True), True)
        if apply_morphs and available:
            for mmd_name, keys in clip.get("morph_tracks", {}).items():
                w = _iyr_sample_vmd_morph(keys, vmd_frame)
                if abs(w) <= 1e-4:
                    continue
                resolved = _iyr_resolve_morph_name(mmd_name, available)
                if resolved is not None and resolved.lower() not in manual_names:
                    add(resolved, w)

    used_lower = {name.lower() for name in weights}

    # 3. Auto lip sync (source adds lip before blink, skipping already-used keys)
    lip_mode = _iyr_lipsync_mode(_iyr_raw(shape, "LipSyncMode", 0))
    if lip_mode != 0 and available:
        gain = _iyr_num(_iyr_get(shape, "LipSyncGain", 1.0, local_frame), 1.0)
        char_filter = _iyr_raw(shape, "LipSyncCharacterName", "")
        if not isinstance(char_filter, str):
            char_filter = ""
        vowels = _iyr_lip_vowels(scene_frame, speech, char_filter, lip_mode, gain, fps)
        for vowel, cand in (("A", _IYR_KEYS_A), ("I", _IYR_KEYS_I), ("U", _IYR_KEYS_U),
                            ("E", _IYR_KEYS_E), ("O", _IYR_KEYS_O)):
            w = vowels.get(vowel, 0.0)
            if w <= 1e-3:
                continue
            resolved = _iyr_resolve_shape_name(available, cand)
            if resolved is None or resolved.lower() in used_lower:
                continue
            used_lower.add(resolved.lower())
            add(resolved, w)

    # 4. Auto blink
    if _iyr_bool(_iyr_raw(shape, "EnableAutoBlink", False), False) and available:
        interval = _iyr_num(_iyr_get(shape, "AutoBlinkInterval", 3.5, local_frame), 3.5)
        blink_w = _iyr_eval_auto_blink(scene_frame, fps, interval, seed=0)
        if blink_w > 1e-3:
            single = _iyr_resolve_shape_name(available, _IYR_KEYS_BLINK)
            if single is not None:
                if single.lower() not in used_lower:
                    used_lower.add(single.lower())
                    add(single, blink_w)
            else:
                for cand in (_IYR_KEYS_BLINK_L, _IYR_KEYS_BLINK_R):
                    resolved = _iyr_resolve_shape_name(available, cand)
                    if resolved is not None and resolved.lower() not in used_lower:
                        used_lower.add(resolved.lower())
                        add(resolved, blink_w)

    return weights


def _iyr_find_key_name(available, name):
    for existing in available:
        if existing == name:
            return existing
    lower = name.lower()
    for existing in available:
        if existing.lower() == lower:
            return existing
    return None


# ---------------------------------------------------------------------------
# Pose timeline / bone tracks / VMD pose
# ---------------------------------------------------------------------------

def _iyr_parse_ipk(raw):
    data = _iyr_decode_gzip_json(raw, "IPK1:")
    if not isinstance(data, dict):
        return None
    def read_entry(e):
        if not isinstance(e, dict):
            return None
        name = e.get("n")
        if not isinstance(name, str) or not name:
            return None
        p = e.get("p") or [0.0, 0.0, 0.0]
        r = e.get("r") or [0.0, 0.0, 0.0, 1.0]
        pos = (_iyr_num(p[0] if len(p) > 0 else 0.0),
               _iyr_num(p[1] if len(p) > 1 else 0.0),
               _iyr_num(p[2] if len(p) > 2 else 0.0))
        q = (_iyr_num(r[0] if len(r) > 0 else 0.0),
             _iyr_num(r[1] if len(r) > 1 else 0.0),
             _iyr_num(r[2] if len(r) > 2 else 0.0),
             _iyr_num(r[3] if len(r) > 3 else 1.0))
        q = _iyr_q_norm(q) if (q[0] ** 2 + q[1] ** 2 + q[2] ** 2 + q[3] ** 2) > 1e-8 else _iyr_q_identity()
        return name, (pos, q)
    base = {}
    for e in data.get("b") or []:
        item = read_entry(e)
        if item:
            base[item[0]] = item[1]
    keyframes = {}
    for kf in data.get("k") or []:
        if not isinstance(kf, dict):
            continue
        f = _iyr_int(kf.get("f", 0), 0)
        for e in kf.get("b") or []:
            item = read_entry(e)
            if item:
                keyframes.setdefault(item[0], []).append((f, item[1]))
    for name in keyframes:
        keyframes[name].sort(key=lambda x: x[0])
    return {"base": base, "keyframes": keyframes}


def _iyr_eval_timeline(tl, frame):
    if not tl:
        return {}
    out = {name: (pos, rot) for name, (pos, rot) in tl["base"].items()}
    for bone_name, keys in tl["keyframes"].items():
        if not keys:
            continue
        prev_k = None
        next_k = None
        for k in keys:
            if k[0] <= frame:
                prev_k = k
            if k[0] >= frame and next_k is None:
                next_k = k
        if prev_k is not None and next_k is not None and prev_k is not next_k:
            span = max(1e-5, float(next_k[0] - prev_k[0]))
            t = _iyr_clamp((frame - prev_k[0]) / span, 0.0, 1.0)
            p0, q0 = prev_k[1]
            p1, q1 = next_k[1]
            pos = (p0[0] + (p1[0] - p0[0]) * t,
                   p0[1] + (p1[1] - p0[1]) * t,
                   p0[2] + (p1[2] - p0[2]) * t)
            rot = _iyr_q_slerp(q0, q1, t)
        elif prev_k is not None:
            pos, rot = prev_k[1]
        elif next_k is not None:
            pos, rot = next_k[1]
        else:
            continue
        out[bone_name] = (pos, rot)
    return out


def _iyr_eval_bone_tracks(shape, local_frame):
    entries = _iyr_raw(shape, "BoneTracks", [])
    if isinstance(entries, str):
        try:
            entries = json.loads(entries)
        except Exception:
            entries = []
    pose = {}
    ik_tracks = {}
    if not isinstance(entries, list):
        return pose, ik_tracks
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        if not _iyr_bool(_iyr_raw(entry, "IsEnabled", True), True):
            continue
        bone_name = _iyr_raw(entry, "BoneName", "")
        if not isinstance(bone_name, str) or not bone_name:
            continue
        rot_deg = (
            _iyr_num(_iyr_get(entry, "RotX", 0.0, local_frame), 0.0),
            _iyr_num(_iyr_get(entry, "RotY", 0.0, local_frame), 0.0),
            _iyr_num(_iyr_get(entry, "RotZ", 0.0, local_frame), 0.0),
        )
        pos = (
            _iyr_num(_iyr_get(entry, "PosX", 0.0, local_frame), 0.0),
            _iyr_num(_iyr_get(entry, "PosY", 0.0, local_frame), 0.0),
            _iyr_num(_iyr_get(entry, "PosZ", 0.0, local_frame), 0.0),
        )
        if max(abs(v) for v in rot_deg) < 1e-7 and max(abs(v) for v in pos) < 1e-10:
            continue
        rot = _iyr_q_euler_deg(rot_deg)
        if bone_name.startswith("[IK] "):
            ik_tracks[bone_name[5:]] = (pos, rot)
            continue
        pose[bone_name] = (pos, rot)
    return pose, ik_tracks


def _iyr_compose_pose(pose, name, pos, rot):
    if name in pose:
        p0, q0 = pose[name]
        pose[name] = (
            (p0[0] + pos[0], p0[1] + pos[1], p0[2] + pos[2]),
            _iyr_q_norm(_iyr_q_mul(q0, rot)),
        )
    else:
        pose[name] = (pos, rot)


def _iyr_eval_vmd_pose(clip, vmd_frame, arm, left_handed=False):
    pose = {}
    if clip is None or vmd_frame is None or arm is None:
        return pose
    exact, lower, humanoid = _iyr_armature_bone_map(arm)
    # Right-handed retarget position scale: source uses leg length / 8 for non-PMX.
    pos_scale = 1.0
    left_leg = humanoid.get("leftupperleg")
    left_foot = humanoid.get("leftfoot")
    if not left_handed and left_leg and left_foot:
        try:
            b0 = arm.data.bones[left_leg]
            b1 = arm.data.bones[left_foot]
            leg_len = abs((b0.head_local - b1.head_local).length)
            if leg_len > 1e-3:
                pos_scale = leg_len / 8.0
        except Exception:
            pos_scale = 1.0
    for raw_name, keys in clip.get("bone_tracks", {}).items():
        target = _iyr_map_vmd_bone(raw_name, exact, lower, humanoid)
        if target is None:
            continue
        raw_pos, raw_rot = _iyr_sample_vmd_bone(keys, vmd_frame)
        # Source !facesNegZ conversion: pos (x,y,-z)*scale, rot (-x,-y,z,w)
        pos = (raw_pos[0] * pos_scale, raw_pos[1] * pos_scale, -raw_pos[2] * pos_scale)
        rot = _iyr_q_norm((-raw_rot[0], -raw_rot[1], raw_rot[2], raw_rot[3]))
        _iyr_compose_pose(pose, target, pos, rot)
    return pose


# ---------------------------------------------------------------------------
# Blender pose application and spring bones
# ---------------------------------------------------------------------------

def _iyr_pose_bone_basis(pb, pos_model, rot_model):
    """Convert source model-local delta (pos, rot) into Blender pose basis."""
    q_delta = _iyr_q_norm(_iyr_model_quat(rot_model))
    v = _iyr_model_vec(pos_model)
    from mathutils import Quaternion, Vector
    r_b = pb.bone.matrix_local.to_quaternion()
    q_bl = Quaternion((q_delta[3], q_delta[0], q_delta[1], q_delta[2]))
    # Preserve the Blender rest matrix (basis == identity when delta == identity):
    # pose_world * rest_world^-1 must equal the source skinning delta.
    basis_rot = r_b.inverted() @ q_bl @ r_b
    basis_loc = r_b.inverted() @ Vector(v)
    pb.rotation_mode = "QUATERNION"
    pb.rotation_quaternion = basis_rot
    pb.location = basis_loc


def _iyr_apply_armature_space_rotation(pb, q_arm):
    """Rotate pose bone (and children) around its head in armature space."""
    from mathutils import Matrix, Quaternion, Vector
    q = Quaternion((q_arm[3], q_arm[0], q_arm[1], q_arm[2]))
    if abs(q.w) > 0.9999999:
        return
    # Current armature-space matrix of the pose bone.
    cur = pb.matrix.copy()
    head = cur.to_translation()
    rot = Matrix.Translation(head) @ q.to_matrix().to_4x4() @ Matrix.Translation(-head)
    new_world = rot @ cur
    if pb.parent is not None:
        parent_pose = pb.parent.matrix.copy()
        rest_local = pb.parent.bone.matrix_local.inverted() @ pb.bone.matrix_local
        new_local = parent_pose.inverted() @ new_world
        pb.matrix_basis = rest_local.inverted() @ new_local
    else:
        rest_local = pb.bone.matrix_local
        pb.matrix_basis = rest_local.inverted() @ new_world


_IYR_SPRING_KEYWORDS = (
    (6, ("breast", "bust", "oppai", "mune", "chest_l", "chest_r", "xiong", "胸", "乳")),
    (2, ("bang", "front_hair", "hair_front", "maegami", "前髪")),
    (3, ("skirt", "qun", "coat", "cape", "cloak", "dress", "sleeve", "frill", "apron",
         "スカート", "コート", "ケープ", "マント", "袖", "フリル", "エプロン", "裾", "裙")),
    (1, ("hair", "ponytail", "twin", "twintale", "ahoge", "braid", "sideburn", "lock",
         "髪", "後髪", "横髪", "ツインテ", "ポニテ", "アホ毛", "もみあげ", "おさげ")),
    (4, ("wing", "ear", "kemomimi", "mimi", "neko", "horn", "羽", "翼", "耳")),
    (5, ("ribbon", "tail", "tie", "scarf", "tassel", "cord", "strap", "belt", "pendant",
         "リボン", "尻尾", "しっぽ", "尾", "ネクタイ", "マフラー", "紐", "房", "ベルト", "ベルト", "飾り")),
)

_IYR_SPRING_DEFAULTS = {
    1: (1.35, 0.48, 0.32, 0.020, 38.0, 1.00),
    2: (2.20, 0.58, 0.18, 0.016, 18.0, 0.65),
    3: (1.85, 0.58, 0.12, 0.030, 34.0, 0.65),
    4: (2.20, 0.52, 0.12, 0.020, 22.0, 0.45),
    5: (1.15, 0.45, 0.28, 0.018, 20.0, 0.85),
    6: (4.80, 0.75, 0.05, 0.020, 12.0, 0.08),
}


def _iyr_sway_category(name):
    lower = (name or "").lower()
    for cat, words in _IYR_SPRING_KEYWORDS:
        for w in words:
            if w in lower:
                return cat
    return 0


def _iyr_is_core_bone(name):
    hid = _iyr_humanoid_id(name)
    if hid is None:
        return False
    if hid in ("root", "hips", "spine", "chest", "upperchest", "neck", "head",
               "lefteye", "righteye"):
        return True
    for prefix in ("leftshoulder", "leftupperarm", "leftlowerarm", "lefthand",
                   "rightshoulder", "rightupperarm", "rightlowerarm", "righthand",
                   "leftupperleg", "leftlowerleg", "leftfoot", "lefttoe",
                   "rightupperleg", "rightlowerleg", "rightfoot", "righttoe"):
        if hid.startswith(prefix):
            return True
    return False


def _iyr_build_spring_chains(arm):
    if arm is None:
        return []
    bones = arm.data.bones
    if not bones:
        return []
    names = [b.name for b in bones]
    children = {b.name: [c.name for c in b.children] for b in bones}
    category = {}
    for name in names:
        if _iyr_is_core_bone(name):
            category[name] = 0
        else:
            category[name] = _iyr_sway_category(name)
    hub = set()
    for name in names:
        cat = category[name]
        if cat == 0:
            continue
        low = name.lower()
        if low.endswith(("root", "_root", ".root", "親", "基準", "基点", "ctrl", "control")):
            hub.add(name)
            continue
        sway_kids = sum(1 for c in children[name] if category.get(c, 0) != 0)
        if sway_kids >= 3:
            hub.add(name)
    visited = set()
    chains = []
    for root in names:
        cat = category[root]
        if cat == 0 or root in hub or root in visited:
            continue
        p = bones[root].parent
        if p is not None and category.get(p.name, 0) == cat and p.name not in hub:
            continue
        # build chain via DFS
        joints = []
        stack = [(root, 0)]
        visited.add(root)
        while stack:
            name, depth = stack.pop()
            if depth > 32:
                continue
            bone = bones[name]
            child_name = None
            for c in bone.children:
                if c.name in visited or c.name in hub:
                    continue
                if category.get(c.name, 0) == 0:
                    continue
                child_name = c.name
                break
            if child_name is not None:
                target = bones[child_name].head_local - bone.head_local
                rest_dir = tuple(target.normalized()) if target.length > 1e-7 else tuple(
                    (bone.tail_local - bone.head_local).normalized())
                length = float(target.length)
            else:
                vec = bone.tail_local - bone.head_local
                rest_dir = tuple(vec.normalized()) if vec.length > 1e-7 else (0.0, 0.0, 1.0)
                length = float(vec.length)
            stiff, drag, grav, hit_r, max_swing, wind_sens = _IYR_SPRING_DEFAULTS.get(cat, _IYR_SPRING_DEFAULTS[1])
            joints.append({
                "bone": name,
                "child": child_name,
                "length": max(length, 1e-4),
                "rest_dir": rest_dir,
                "category": cat,
                "stiff": stiff,
                "drag": drag,
                "grav": grav,
                "hit_r": hit_r,
                "max_swing": math.radians(max_swing),
                "wind_sens": wind_sens,
                "world_inertia": 0.35,
            })
            kids = [c.name for c in bone.children
                    if category.get(c.name, 0) != 0 and c.name not in hub and c.name not in visited]
            for kid in reversed(kids):
                visited.add(kid)
                stack.append((kid, depth + 1))
        if joints:
            chains.append({"root": root, "category": cat, "joints": joints})
    return chains


def _iyr_spring_colliders(arm, model_height):
    """Approximate anatomical sphere colliders for core bones."""
    m = model_height / 1.5 if model_height > 0.05 else 1.0
    result = []
    for bone in arm.data.bones:
        hid = _iyr_humanoid_id(bone.name)
        if hid == "head":
            result.append((bone.name, 0.115 * m, (0.0, 0.0, 0.08 * m)))
        elif hid in ("spine", "chest"):
            result.append((bone.name, 0.11 * m, (0.0, 0.0, 0.0)))
        elif hid in ("leftupperleg", "rightupperleg"):
            result.append((bone.name, 0.10 * m, (0.0, 0.0, 0.0)))
        elif hid in ("leftlowerleg", "rightlowerleg"):
            result.append((bone.name, 0.068 * m, (0.0, 0.0, 0.0)))
    return result


def _iyr_run_spring(arm, chains, state, scene_frame, fps, local_frame, shape, colliders):
    """One deterministic Verlet spring step for all chains; mutates pose bones."""
    import bpy
    if not chains:
        return
    from mathutils import Vector
    stiffness_scale = _iyr_num(_iyr_get(shape, "SpringStiffness", 1.0, local_frame), 1.0)
    drag_scale = _iyr_num(_iyr_get(shape, "SpringDrag", 1.0, local_frame), 1.0)
    gravity_scale = _iyr_num(_iyr_get(shape, "SpringGravity", 1.0, local_frame), 1.0)
    wind_strength = max(0.0, _iyr_num(_iyr_get(shape, "SpringWindStrength", 0.0, local_frame), 0.0))
    wind_dir_deg = _iyr_num(_iyr_get(shape, "SpringWindDirection", 0.0, local_frame), 0.0)
    enable_colliders = _iyr_bool(_iyr_raw(shape, "SpringEnableColliders", True), True)
    dt = 1.0 / _iyr_clamp(fps, 1.0, 240.0)
    time_sec = float(scene_frame) / max(fps, 1.0)
    # model-space gravity (0,-1,0) and wind (sin,0,cos) -> Blender local (Z-up)
    gravity_dir = Vector((0.0, 0.0, -1.0))
    wr = math.radians(wind_dir_deg)
    wind_dir = Vector((math.sin(wr), -math.cos(wr), 0.0))
    wx, wy, wz = shape.get('scene_wind', (0,0,0))
    scene_wind = Vector((wx,-wz,wy))
    # armature height as meter scale reference
    if arm.data.bones:
        zs = [b.head_local.z for b in arm.data.bones] + [b.tail_local.z for b in arm.data.bones]
        model_height = max(zs) - min(zs) if zs else 1.5
    else:
        model_height = 1.5
    meters_to_stage = max(1e-4, model_height / 1.5)

    cursor = 0
    for chain in chains:
        for joint in chain["joints"]:
            pb = arm.pose.bones.get(joint["bone"])
            if pb is None:
                cursor += 1
                continue
            # Make sure pose matrices reflect prior rotations / base pose.
            bpy.context.view_layer.update()
            head = pb.head.copy()
            if joint["child"]:
                child_pb = arm.pose.bones.get(joint["child"])
                base_dir_v = (child_pb.head - head) if child_pb is not None else (pb.tail - head)
            else:
                base_dir_v = pb.tail - head
            if base_dir_v.length < 1e-7:
                base_dir_v = Vector(joint["rest_dir"])
            base_dir = base_dir_v.normalized()
            length = joint["length"]
            rest_tip = head + base_dir * length

            key = cursor
            entry = state.get(key)
            if entry is None:
                cur = rest_tip.copy()
                prev = rest_tip.copy()
                prev_head = head.copy()
            else:
                cur = entry[0].copy()
                prev = entry[1].copy()
                prev_head = entry[2].copy()

            # carry along head motion with inertia ratio
            inertia_ratio = joint["world_inertia"]
            head_delta = head - prev_head
            uncarried = head_delta * inertia_ratio
            max_uncarried = length * _iyr_clamp(inertia_ratio * 0.45, 0.05, 0.14)
            if uncarried.length > max_uncarried and uncarried.length > 1e-9:
                total_carry = head_delta - uncarried * (max_uncarried / uncarried.length)
            else:
                total_carry = head_delta * (1.0 - inertia_ratio)
            cur += total_carry
            prev += total_carry

            eff_stiff = _iyr_clamp(joint["stiff"] * stiffness_scale, 0.0, 12.0)
            eff_drag = _iyr_clamp(joint["drag"] * drag_scale, 0.02, 0.98)
            keep = math.pow(1.0 - eff_drag, dt * 60.0)
            raw_vel = cur - prev
            max_vel = length * 0.18
            if raw_vel.length > max_vel and raw_vel.length > 1e-9:
                raw_vel *= max_vel / raw_vel.length
            inertia = raw_vel * keep
            stiff_blend = 1.0 - math.exp(-eff_stiff * dt * 7.5)
            stiffness_pull = (rest_tip - cur) * stiff_blend

            ext_accel = gravity_dir * (joint["grav"] * gravity_scale)
            ext_accel += scene_wind * joint['wind_sens']
            if wind_strength > 1e-4 and joint["wind_sens"] > 1e-4:
                gust = 0.5 + 0.5 * (
                    0.65 * math.sin(time_sec * 2.3 + cursor * 1.17)
                    + 0.35 * math.sin(time_sec * 5.1 + cursor * 0.73)
                )
                ext_accel += wind_dir * (wind_strength * joint["wind_sens"] * (0.55 + 0.90 * gust) * 0.85)
            external_force = ext_accel * (dt * meters_to_stage * 0.85)
            nxt = cur + inertia + stiffness_pull + external_force

            dir_vec = nxt - head
            if dir_vec.length > 1e-10:
                next_dir = dir_vec.normalized()
            else:
                next_dir = base_dir.copy()
            max_swing = joint["max_swing"]
            dot = _iyr_clamp(base_dir.dot(next_dir), -1.0, 1.0)
            if dot < math.cos(max_swing):
                ang = math.acos(dot)
                t = max_swing / max(ang, 1e-5)
                next_dir = base_dir.lerp(next_dir, t)
                if next_dir.length > 1e-9:
                    next_dir.normalize()
            nxt = head + next_dir * length

            # simple sphere collider push-out
            if enable_colliders and colliders:
                for bone_name, radius, offset in colliders:
                    cpb = arm.pose.bones.get(bone_name)
                    if cpb is None:
                        continue
                    center = cpb.head + Vector(_iyr_model_vec(offset))
                    keep_r = radius + joint["hit_r"]
                    diff = nxt - center
                    if diff.length < keep_r and diff.length > 1e-7:
                        nxt = center + diff.normalized() * keep_r
                dir_vec = nxt - head
                if dir_vec.length > 1e-10:
                    nxt = head + dir_vec.normalized() * length
                    next_dir = (nxt - head).normalized()

            q_delta = _iyr_q_between(tuple(base_dir), tuple(next_dir))
            if abs(q_delta[3]) < 0.999999:
                _iyr_apply_armature_space_rotation(pb, q_delta)

            actual_disp = nxt - cur
            max_out = length * 0.14
            if actual_disp.length > max_out and actual_disp.length > 1e-9:
                actual_disp *= max_out / actual_disp.length
            state[key] = (nxt.copy(), (nxt - actual_disp).copy(), head.copy())
            cursor += 1


# ---------------------------------------------------------------------------
# Public entry point
# ---------------------------------------------------------------------------

def iy_rig(scene, obj, shape, frame, root, speech):
    """Apply Iyahon model custom shape keys, rig/pose, VMD, blink, lip sync and springs."""
    import bpy
    import os

    if scene is None or not hasattr(scene, "objects") or not hasattr(scene, "render"):
        raise ValueError("scene must be a bpy scene")
    if obj is None:
        raise ValueError("obj must be a Blender object")
    if not isinstance(shape, dict):
        raise ValueError("shape must be an object")
    if isinstance(shape.get("ShapeParameter"), dict):
        shape = shape["ShapeParameter"]

    base_frame = frame
    frame_is_obj = hasattr(frame, "markers") or hasattr(frame, "length")
    try:
        frame_int = int(frame)
    except (TypeError, ValueError):
        raise ValueError("frame must be an integer") from None

    root_text = str(root) if root is not None else ""
    speech_items = speech
    fps = _studio_rig_fps(scene)

    meshes = _iyr_meshes(obj)
    if not meshes:
        return None

    # 1. Custom shape keys (ISK1:)
    _iyr_apply_custom_shape_keys(meshes, _iyr_raw(shape, "CustomShapeKeysData", ""))

    # 2. Custom rig / weights / IK (IRG1:)
    rig_data = _iyr_parse_irg(_iyr_raw(shape, "CustomRigData", ""))
    arm = None
    if rig_data and rig_data.get("has_skeleton"):
        arm = _iyr_build_custom_armature(scene, obj, meshes, rig_data)
    else:
        arm = _iyr_find_armature(obj)
        if rig_data and arm is not None:
            _iyr_apply_weights_to_base_armature(meshes, arm, rig_data)
    ik_targets = _iyr_setup_ik(scene, arm, rig_data) if arm is not None else {}

    available = _iyr_shape_key_names(meshes)

    # 3. VMD clip
    vmd_path = _iyr_raw(shape, "VmdFilePath", "")
    if isinstance(vmd_path, str) and vmd_path.strip():
        import os
        if root_text and not os.path.isabs(vmd_path):
            vmd_path = os.path.join(root_text, vmd_path.replace("\\", "/"))
        clip = _iyr_parse_vmd(vmd_path)
    else:
        clip = None
    model_path = _iyr_raw(shape, "FilePath", "")
    model_ext = os.path.splitext(str(model_path).replace("\\", "/").lower())[1] if isinstance(model_path, str) else ""
    vmd_left_handed = model_ext in (".pmx", ".pmd")

    # 4. Pose timeline
    timeline = _iyr_parse_ipk(_iyr_raw(shape, "BonePoseTimelineData", ""))

    # 5. Spring chains
    enable_spring = _iyr_bool(_iyr_raw(shape, "EnableSpringBone", False), False)
    spring_chains = _iyr_build_spring_chains(arm) if (enable_spring and arm is not None) else []
    spring_state = {}

    scene_start = int(scene.frame_start)
    scene_end = int(scene.frame_end)
    if scene_end < scene_start:
        scene_end = scene_start
    frames = list(range(scene_start, scene_end + 1))

    cleared = set()
    arm_pose_bones = arm.pose.bones if arm is not None else None
    union_bones = set()
    if arm is not None:
        # union of bones that can be driven
        if clip is not None:
            exact, lower, humanoid = _iyr_armature_bone_map(arm)
            for raw_name in clip.get("bone_tracks", {}):
                mapped = _iyr_map_vmd_bone(raw_name, exact, lower, humanoid)
                if mapped:
                    union_bones.add(mapped)
        if timeline:
            for name in timeline["base"]:
                if arm_pose_bones.get(name) is not None:
                    union_bones.add(name)
            for name in timeline["keyframes"]:
                if arm_pose_bones.get(name) is not None:
                    union_bones.add(name)
        entries = _iyr_raw(shape, "BoneTracks", [])
        if isinstance(entries, str):
            try:
                entries = json.loads(entries)
            except Exception:
                entries = []
        if isinstance(entries, list):
            for entry in entries:
                if isinstance(entry, dict):
                    bn = _iyr_raw(entry, "BoneName", "")
                    if isinstance(bn, str) and bn and not bn.startswith("[IK] ") and arm_pose_bones.get(bn) is not None:
                        union_bones.add(bn)
        for chain in spring_chains:
            for joint in chain["joints"]:
                if arm_pose_bones.get(joint["bone"]) is not None:
                    union_bones.add(joint["bone"])
        for name in union_bones:
            pb = arm_pose_bones.get(name)
            if pb is None:
                continue
            pb.rotation_mode = "QUATERNION"
            _studio_rig_clear_once(cleared, arm, f'pose.bones["{name}"].rotation_quaternion')
            _studio_rig_clear_once(cleared, arm, f'pose.bones["{name}"].location')

    # 6. Shape key animation targets (compute union first so boundary frames get zeros)
    shape_frames = []
    shape_union = set()
    for scene_frame in frames:
        local_frame = _iyr_frame_for(base_frame, frame_int, frame_is_obj, scene, scene_frame)
        rel_frame = scene_frame - scene_start
        vmd_frame = _iyr_vmd_frame(shape, clip, local_frame, fps)
        weights = _iyr_eval_shape_weights(
            shape, available, local_frame, rel_frame, fps, speech_items, clip, vmd_frame
        )
        shape_frames.append((scene_frame, local_frame, weights))
        shape_union.update(weights.keys())

    # Apply shape key keyframes
    if available:
        union_lower = {name.lower() for name in shape_union}
        block_targets = []
        for mesh_obj in meshes:
            keys = mesh_obj.data.shape_keys
            if keys is None:
                continue
            for index, block in enumerate(keys.key_blocks):
                if index == 0:
                    continue
                _studio_rig_clear_once(cleared, block.id_data, block.path_from_id("value"))
                if block.name.lower() in union_lower:
                    block_targets.append(block)
                else:
                    # Newly-created Blender 5.x shape keys default to 1.0; source defaults to 0.
                    block.value = 0.0
        if block_targets:
            min_by_block = {}
            max_by_block = {}
            for _scene_frame, _local_frame, weights in shape_frames:
                lower_map = {name.lower(): w for name, w in weights.items()}
                for block in block_targets:
                    val = float(lower_map.get(block.name.lower(), 0.0))
                    min_by_block[block.name] = min(min_by_block.get(block.name, 0.0), val)
                    max_by_block[block.name] = max(max_by_block.get(block.name, 0.0), val)
            for block in block_targets:
                # Source allows negative / >100% exaggeration; Blender clamps to slider range.
                block.slider_min = min(block.slider_min, min_by_block.get(block.name, 0.0))
                block.slider_max = max(block.slider_max, max_by_block.get(block.name, 0.0))
            for scene_frame, local_frame, weights in shape_frames:
                lower_map = {name.lower(): w for name, w in weights.items()}
                for block in block_targets:
                    block.value = float(lower_map.get(block.name.lower(), 0.0))
                    block.keyframe_insert(data_path="value", frame=scene_frame)

    # 7. Per-frame pose + spring + IK keyframes
    if arm is not None:
        colliders = _iyr_spring_colliders(arm, 0.0) if spring_chains else []
        if colliders:
            zs = [b.head_local.z for b in arm.data.bones] + [b.tail_local.z for b in arm.data.bones]
            h = max(zs) - min(zs) if zs else 1.5
            colliders = _iyr_spring_colliders(arm, h)
        for scene_frame in frames:
            local_frame = _iyr_frame_for(base_frame, frame_int, frame_is_obj, scene, scene_frame)
            # reset driven bones to rest before applying this frame's deltas
            for name in union_bones:
                pb = arm_pose_bones.get(name)
                if pb is None:
                    continue
                pb.rotation_mode = "QUATERNION"
                pb.rotation_quaternion = (1.0, 0.0, 0.0, 0.0)
                pb.location = (0.0, 0.0, 0.0)

            rig_weight = _iyr_clamp(
                _iyr_num(_iyr_get(shape, "RigPoseWeight", 100.0, local_frame), 100.0) / 100.0,
                0.0, 1.0,
            )
            pose = {}
            vmd_frame = _iyr_vmd_frame(shape, clip, local_frame, fps)
            if clip is not None and rig_weight > 1e-4:
                vmd_pose = _iyr_eval_vmd_pose(clip, vmd_frame, arm, vmd_left_handed)
                for name, (pos, rot) in vmd_pose.items():
                    _iyr_compose_pose(pose, name, pos, rot)
            if timeline:
                for name, (pos, rot) in _iyr_eval_timeline(timeline, local_frame).items():
                    pose[name] = (pos, rot)
            track_pose, ik_tracks = _iyr_eval_bone_tracks(shape, local_frame)
            for name, (pos, rot) in track_pose.items():
                _iyr_compose_pose(pose, name, pos, rot)

            # Apply base pose deltas (blended by RigPoseWeight)
            for name, (pos, rot) in pose.items():
                pb = arm_pose_bones.get(name)
                if pb is None:
                    continue
                p = (pos[0] * rig_weight, pos[1] * rig_weight, pos[2] * rig_weight)
                q = _iyr_slerp_delta(rot, rig_weight)
                _iyr_pose_bone_basis(pb, p, q)

            # IK targets / tip rotation
            if ik_targets:
                for target_info in ik_targets.values():
                    con = target_info["constraint"]
                    _studio_rig_clear_once(
                        cleared, arm,
                        f'pose.bones["{target_info["mid_bone"]}"].constraints["{con.name}"].influence',
                    )
                    con.influence = 0.0
                bpy.context.view_layer.update()
            for ik_name, target_info in ik_targets.items():
                con = target_info["constraint"]
                track = ik_tracks.get(ik_name)
                if track is None:
                    con.influence = 0.0
                    con.keyframe_insert(data_path="influence", frame=scene_frame)
                    continue
                pos, rot = track
                eff_w = _iyr_clamp(target_info["spec"]["weight"] * rig_weight, 0.0, 1.0)
                from mathutils import Vector
                tip_pb = arm_pose_bones.get(target_info["tip_bone"])
                if tip_pb is not None:
                    base_tip = tip_pb.head.copy()
                else:
                    base_tip = Vector((0.0, 0.0, 0.0))
                delta_local = Vector(_iyr_model_vec(pos))
                target_info["target"].location = (
                    base_tip.x + delta_local.x,
                    base_tip.y + delta_local.y,
                    base_tip.z + delta_local.z,
                )
                target_info["target"].keyframe_insert(data_path="location", frame=scene_frame)
                con.influence = eff_w
                con.keyframe_insert(data_path="influence", frame=scene_frame)
                if tip_pb is not None and eff_w > 1e-4:
                    q = _iyr_slerp_delta(rot, eff_w)
                    _iyr_pose_bone_basis(tip_pb, (0.0, 0.0, 0.0), q)

            if spring_chains:
                bpy.context.view_layer.update()
                _iyr_run_spring(
                    arm, spring_chains, spring_state, scene_frame - scene_start, fps, local_frame,
                    shape, colliders,
                )
                bpy.context.view_layer.update()

            # Keyframe all driven pose bones for this frame
            for name in union_bones:
                pb = arm_pose_bones.get(name)
                if pb is None:
                    continue
                pb.keyframe_insert(data_path="rotation_quaternion", frame=scene_frame)
                pb.keyframe_insert(data_path="location", frame=scene_frame)

    try:
        scene.frame_set(int(scene.frame_current))
    except Exception:
        pass
    return None


def _iyr_frame_for(base_frame, frame_int, frame_is_obj, scene, scene_frame):
    """Map scene frame to Iyahon item-local frame."""
    offset = int(scene_frame) - int(scene.frame_start)
    value = frame_int + offset
    if frame_is_obj and base_frame is not None:
        return _IyrFrame(value, base_frame)
    return _IyrFrame(value)
