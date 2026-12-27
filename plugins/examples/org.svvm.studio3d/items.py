"""SVVM Studio 3D items: builds native, UI-editable Blender objects from spec['items']."""

import json
import math
from pathlib import Path

_S3D_ITEMS_TYPES = ("text", "plane", "cube", "sphere", "model", "primitive")
_S3D_ITEMS_MODEL_EXTS = (".glb", ".gltf", ".vrm", ".obj", ".fbx", ".pmx", ".pmd", ".stl", ".ply", ".3mf")
_S3D_ITEMS_KEYS = frozenset((
    "type", "name", "location", "rotation", "scale", "color", "roughness",
    "metallic", "unlit", "text", "extrude", "image", "texture", "path", "billboard",
    "modifiers", "keyframes", "z", "svvm_z", "tint", "material_override",
    "emissive", "emissive_intensity", "transmission", "ior", "cull_backface",
    "normalize_size", "unit_scale", "ground_to_origin", "model_fit",
    "part_visibility", "primitive", "primitive_params", "embedded_mesh",
))
_S3D_ITEMS_DEFAULT_COLOR = (0.8, 0.8, 0.8, 1.0)


def _s3d_items_number(value, field):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{field} must be a number")
    value = float(value)
    if not math.isfinite(value):
        raise ValueError(f"{field} must be finite")
    return value


def _s3d_items_vec(value, n, field, scalar=False):
    if scalar and isinstance(value, (int, float)) and not isinstance(value, bool):
        return (_s3d_items_number(value, field),) * n
    if not isinstance(value, (list, tuple)) or len(value) != n:
        raise ValueError(f"{field} must be a list of {n} numbers")
    return tuple(_s3d_items_number(v, field) for v in value)


def _s3d_items_path(value, field):
    if not isinstance(value, str) or not value:
        raise ValueError(f"{field} must be a non-empty path string")
    p = Path(value).expanduser()
    if not p.is_absolute():
        p = Path.cwd() / p
    p = p.resolve()
    if not p.is_file():
        raise ValueError(f"{field} not found: {p}")
    return p


def _s3d_items_color(value):
    if isinstance(value, str):
        h = value.strip().lstrip("#")
        if len(h) == 3:
            h = "".join(c * 2 for c in h)
        if len(h) == 6:
            h += "ff"
        if len(h) != 8:
            raise ValueError("color hex must be #rgb, #rrggbb or #rrggbbaa")
        try:
            raw = [int(h[i:i + 2], 16) / 255.0 for i in (0, 2, 4, 6)]
        except ValueError:
            raise ValueError(f"invalid hex color: {value!r}") from None
        lin = tuple(
            c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
            for c in raw[:3]
        )
        return (*lin, raw[3])
    if isinstance(value, (list, tuple)) and len(value) in (3, 4):
        vals = [_s3d_items_number(c, "color") for c in value]
        if any(c < 0.0 or c > 1.0 for c in vals):
            raise ValueError("color components must be in 0..1")
        return (*vals, 1.0) if len(vals) == 3 else tuple(vals)
    raise ValueError("color must be a hex string or [r, g, b(, a)] in 0..1")


def _s3d_items_socket(node, *names):
    for name in names:
        sock = node.inputs.get(name)
        if sock is not None:
            return sock
    return None


def _s3d_items_material(bpy, name, color, roughness, metallic, unlit, image=None,
                        emissive=None, emissive_intensity=0.0, transmission=0.0,
                        ior=1.45, cull_backface=False):
    mat = bpy.data.materials.new(f"{name}_mat")
    mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    out = nodes.get("Material Output")
    if out is None:
        out = nodes.new("ShaderNodeOutputMaterial")
    bsdf = nodes.get("Principled BSDF")
    if bsdf is None:
        bsdf = nodes.new("ShaderNodeBsdfPrincipled")
        links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])

    col = color if color is not None else _S3D_ITEMS_DEFAULT_COLOR
    tex = None
    src = None
    alpha = None
    mat.diffuse_color = col
    if image is not None:
        tex = nodes.new("ShaderNodeTexImage")
        tex.image = image
        tex.location = (-520, 160)
        src = tex.outputs["Color"]
        alpha = tex.outputs["Alpha"]
        if col[3] < 1.0:
            opacity = nodes.new("ShaderNodeMath")
            opacity.operation = 'MULTIPLY'
            links.new(alpha, opacity.inputs[0])
            opacity.inputs[1].default_value = col[3]
            alpha = opacity.outputs[0]
        if color is not None:
            mix = nodes.new("ShaderNodeMixRGB")
            mix.blend_type = 'MULTIPLY'
            mix.location = (-260, 160)
            mix.inputs["Fac"].default_value = 1.0
            mix.inputs["Color1"].default_value = col
            links.new(tex.outputs["Color"], mix.inputs["Color2"])
            src = mix.outputs["Color"]

    if unlit:
        emit = nodes.new("ShaderNodeEmission")
        emit.location = (-40, 120)
        emit.inputs["Color"].default_value = col
        emit.inputs["Strength"].default_value = 1.0
        if src is not None:
            links.new(src, emit.inputs["Color"])
        nodes.remove(bsdf)
        if tex is not None or col[3] < 1.0:
            transparent = nodes.new("ShaderNodeBsdfTransparent")
            transparent.location = (-40, -140)
            mixs = nodes.new("ShaderNodeMixShader")
            mixs.location = (180, 0)
            if tex is not None:
                links.new(alpha, mixs.inputs["Fac"])
            else:
                mixs.inputs["Fac"].default_value = col[3]
            links.new(transparent.outputs["BSDF"], mixs.inputs[1])
            links.new(emit.outputs["Emission"], mixs.inputs[2])
            links.new(mixs.outputs["Shader"], out.inputs["Surface"])
        else:
            links.new(emit.outputs["Emission"], out.inputs["Surface"])
    else:
        base = bsdf.inputs["Base Color"]
        base.default_value = col
        if src is not None:
            links.new(src, base)
        bsdf.inputs["Roughness"].default_value = roughness
        bsdf.inputs["Metallic"].default_value = metallic
        if tex is not None:
            links.new(alpha, bsdf.inputs["Alpha"])
        elif col[3] < 1.0:
            bsdf.inputs["Alpha"].default_value = col[3]
        if emissive is not None:
            em_col = _s3d_items_color(emissive)[:3]
            em_sock = _s3d_items_socket(bsdf, "Emission Color", "Emission")
            if em_sock is not None:
                em_sock.default_value = (*em_col, 1.0) if len(em_sock.default_value) == 4 else em_col
            strength = _s3d_items_socket(bsdf, "Emission Strength")
            if strength is not None:
                strength.default_value = max(0.0, float(emissive_intensity))
        trans = _s3d_items_socket(bsdf, "Transmission Weight", "Transmission")
        if trans is not None:
            trans.default_value = max(0.0, min(1.0, float(transmission)))
        ior_sock = _s3d_items_socket(bsdf, "IOR")
        if ior_sock is not None:
            ior_sock.default_value = float(ior)

    if hasattr(mat, "use_backface_culling"):
        mat.use_backface_culling = bool(cull_backface)
    if tex is not None or col[3] < 1.0:
        if hasattr(mat, "surface_render_method"):
            mat.surface_render_method = 'BLENDED'
        else:
            mat.blend_method = 'BLEND'
    return mat

def _s3d_items_mesh(bpy, name, kind):
    import bmesh

    if kind == "plane":
        mesh = bpy.data.meshes.new(name)
        mesh.from_pydata(
            [(-0.5, -0.5, 0.0), (0.5, -0.5, 0.0), (0.5, 0.5, 0.0), (-0.5, 0.5, 0.0)],
            [],
            [(0, 1, 2, 3)],
        )
        uv = mesh.uv_layers.new(name="UVMap")
        for loop, coord in zip(uv.data, ((0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0))):
            loop.uv = coord
        mesh.update()
        return mesh

    bm = bmesh.new()
    if kind == "cube":
        bmesh.ops.create_cube(bm, size=1.0, calc_uvs=True)
    else:
        bmesh.ops.create_uvsphere(bm, u_segments=32, v_segments=16, radius=0.5, calc_uvs=True)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    if kind == "sphere":
        for poly in mesh.polygons:
            poly.use_smooth = True
    return mesh


def _s3d_items_transform(obj, loc, rot_deg, scale):
    obj.location = loc
    obj.rotation_mode = 'XYZ'
    obj.rotation_euler = tuple(math.radians(a) for a in rot_deg)
    obj.scale = scale


def _studio_enable_mmd_tools():
    import addon_utils
    for module in addon_utils.modules():
        if module.__name__.split('.')[-1] == 'mmd_tools':
            if addon_utils.check(module.__name__)[1] or addon_utils.enable(module.__name__):
                return
    raise ValueError('PMX / VMD には Blender の MMD Tools が必要です。')


def _s3d_items_update(bpy):
    try:
        bpy.context.view_layer.update()
    except Exception:
        pass


def _s3d_items_bounds(objects):
    from mathutils import Vector

    lo = [float("inf"), float("inf"), float("inf")]
    hi = [-float("inf"), -float("inf"), -float("inf")]
    found = False
    for obj in objects:
        if obj.type != "MESH":
            continue
        mat = obj.matrix_world
        mesh = obj.data
        if len(mesh.vertices) <= 20000:
            for vert in mesh.vertices:
                point = mat @ vert.co
                for axis in range(3):
                    if point[axis] < lo[axis]:
                        lo[axis] = point[axis]
                    if point[axis] > hi[axis]:
                        hi[axis] = point[axis]
        else:
            for corner in obj.bound_box:
                point = mat @ Vector(corner)
                for axis in range(3):
                    if point[axis] < lo[axis]:
                        lo[axis] = point[axis]
                    if point[axis] > hi[axis]:
                        hi[axis] = point[axis]
        found = True
    return (tuple(lo), tuple(hi)) if found else None


def _s3d_items_ground_mesh(mesh):
    if not mesh.vertices:
        return
    xs = [v.co.x for v in mesh.vertices]
    ys = [v.co.y for v in mesh.vertices]
    zs = [v.co.z for v in mesh.vertices]
    cx = (min(xs) + max(xs)) * 0.5
    my = min(ys)
    cz = (min(zs) + max(zs)) * 0.5
    for vert in mesh.vertices:
        vert.co.x -= cx
        vert.co.y -= my
        vert.co.z -= cz
    mesh.update()


def _s3d_items_primitive_mesh(bpy, name, kind, params):
    import bmesh

    segs = max(3, min(64, int(round(params.get("segments", 24)))))
    rings = max(3, min(48, int(round(params.get("rings", 16)))))
    sub = max(0, min(4, int(round(params.get("subdivisions", 2)))))
    tube = max(0.05, min(0.90, float(params.get("tube_radius", 0.35))))
    smooth = bool(params.get("smooth", True))
    bm = bmesh.new()
    try:
        if kind == "cube":
            bmesh.ops.create_cube(bm, size=1.0, calc_uvs=True)
            smooth = False
        elif kind == "uv_sphere":
            bmesh.ops.create_uvsphere(bm, u_segments=segs, v_segments=rings, radius=0.5, calc_uvs=True)
        elif kind == "ico_sphere":
            bmesh.ops.create_icosphere(bm, subdivisions=sub, radius=0.5, calc_uvs=True)
        elif kind == "circle":
            bmesh.ops.create_circle(bm, cap_ends=True, cap_tris=False, segments=segs, radius=0.5, calc_uvs=True)
            smooth = False
        elif kind in ("cylinder", "cone"):
            bmesh.ops.create_cone(
                bm, cap_ends=True, cap_tris=False, segments=segs,
                radius1=0.5, radius2=0.5 if kind == "cylinder" else 0.0,
                depth=1.0, calc_uvs=True,
            )
            for vert in bm.verts:
                x, y, z = vert.co
                vert.co = (x, z, -y)
        elif kind == "torus":
            major_segs, minor_segs = segs, rings
            major_r = 0.5 / (1.0 + tube)
            minor_r = major_r * tube
            uv_layer = bm.loops.layers.uv.new("UVMap")
            grid = []
            for u in range(major_segs):
                phi = 2.0 * math.pi * u / major_segs
                rx, rz = math.cos(phi), -math.sin(phi)
                row = []
                for v in range(minor_segs):
                    theta = 2.0 * math.pi * v / minor_segs
                    radial = major_r + minor_r * math.cos(theta)
                    vert = bm.verts.new((rx * radial, minor_r * math.sin(theta), rz * radial))
                    row.append((vert, u / major_segs, v / minor_segs))
                grid.append(row)
            for u in range(major_segs):
                u1 = (u + 1) % major_segs
                for v in range(minor_segs):
                    v1 = (v + 1) % minor_segs
                    corners = (grid[u][v], grid[u1][v], grid[u1][v1], grid[u][v1])
                    face = bm.faces.new([c[0] for c in corners])
                    for loop, corner in zip(face.loops, corners):
                        loop[uv_layer].uv = (corner[1], corner[2])
        else:
            raise ValueError(f"unsupported primitive: {kind}")
        mesh = bpy.data.meshes.new(name)
        bm.to_mesh(mesh)
    finally:
        bm.free()
    if kind not in ("cube", "circle"):
        for poly in mesh.polygons:
            poly.use_smooth = bool(smooth) and len(poly.vertices) <= 4
    mesh.update()
    return mesh


def _s3d_items_sample_bezier(points, interp, steps, closed):
    def pos(pt):
        return (pt["x"], pt["y"], pt["z"])

    def sub(a, b):
        return (a[0] - b[0], a[1] - b[1], a[2] - b[2])

    def add(a, b):
        return (a[0] + b[0], a[1] + b[1], a[2] + b[2])

    def mul(a, s):
        return (a[0] * s, a[1] * s, a[2] * s)

    count = len(points)
    span_count = count if closed else count - 1
    result = []
    for span in range(span_count):
        i1 = span
        i2 = (span + 1) % count
        i0 = (span - 1) % count if closed else max(0, span - 1)
        i3 = (span + 2) % count if closed else min(count - 1, span + 2)
        a, b = points[i1], points[i2]
        p0, p3 = pos(a), pos(b)
        prev = p0 if i0 == i1 else pos(points[i0])
        nxt = p3 if i3 == i2 else pos(points[i3])
        end_step = steps if (not closed and span == span_count - 1) else steps - 1
        for k in range(end_step + 1):
            t = k / steps
            u = 1.0 - t
            if interp == "linear":
                p = tuple(p0[i] + (p3[i] - p0[i]) * t for i in range(3))
            elif interp == "quadratic":
                c1 = add(p0, a.get("handle_out", [0.0, 0.0, 0.0]))
                c2 = add(p3, b.get("handle_in", [0.0, 0.0, 0.0]))
                c = mul(add(c1, c2), 0.5)
                p = tuple(
                    p0[i] * (u * u) + c[i] * (2.0 * u * t) + p3[i] * (t * t)
                    for i in range(3)
                )
            else:
                t2, t3 = t * t, t * t * t
                p = tuple(
                    0.5 * (
                        2.0 * p0[i]
                        + (-prev[i] + p3[i]) * t
                        + (2.0 * prev[i] - 5.0 * p0[i] + 4.0 * p3[i] - nxt[i]) * t2
                        + (-prev[i] + 3.0 * p0[i] - 3.0 * p3[i] + nxt[i]) * t3
                    )
                    for i in range(3)
                )
            s_smooth = t * t * (3.0 - 2.0 * t)
            size = a["size"] + (b["size"] - a["size"]) * s_smooth
            tilt = a.get("tilt", 0.0) + (b.get("tilt", 0.0) - a.get("tilt", 0.0)) * t
            result.append((p[0], p[1], p[2], size, tilt))
    return result


def _s3d_items_bezier_curve(bpy, name, params, ground=False):
    cu = bpy.data.curves.new(name, type='CURVE')
    cu.dimensions = '3D'
    cu.bevel_depth = 1.0
    sides = max(3, min(64, int(params.get("sides", 12))))
    cu.bevel_resolution = max(0, min(8, (sides - 4) // 4))
    cu.resolution_u = max(2, min(64, int(params.get("resolution", 16))))
    cu.use_fill_caps = params.get("start_cap", "flat") != "none" or params.get("end_cap", "flat") != "none"
    points = params.get("points") or []
    interp = params.get("interpolation", "cubic")
    closed = bool(params.get("closed", False))
    shift = None
    if ground and points:
        minx = min(p["x"] for p in points)
        maxx = max(p["x"] for p in points)
        miny = min(p["y"] for p in points)
        minz = min(p["z"] for p in points)
        maxz = max(p["z"] for p in points)
        shift = (-(minx + maxx) * 0.5, -miny, -(minz + maxz) * 0.5)
    if len(points) >= 2:
        if interp == "cubic":
            spline = cu.splines.new('BEZIER')
            spline.bezier_points.add(len(points) - 1)
            for bp, pt in zip(spline.bezier_points, points):
                x, y, z = pt["x"], pt["y"], pt["z"]
                if shift is not None:
                    x += shift[0]
                    y += shift[1]
                    z += shift[2]
                bp.co = (x, y, z)
                hi = pt.get("handle_in", [0.0, 0.0, 0.0])
                ho = pt.get("handle_out", [0.0, 0.0, 0.0])
                bp.handle_left = (x + hi[0], y + hi[1], z + hi[2])
                bp.handle_right = (x + ho[0], y + ho[1], z + ho[2])
                bp.handle_left_type = 'FREE'
                bp.handle_right_type = 'FREE'
                bp.radius = float(pt.get("size", 18.0))
                if hasattr(bp, "tilt"):
                    bp.tilt = math.radians(float(pt.get("tilt", 0.0)))
            spline.use_cyclic_u = closed
        else:
            sampled = _s3d_items_sample_bezier(points, interp, int(params.get("resolution", 16)), closed)
            if sampled:
                spline = cu.splines.new('POLY')
                spline.points.add(len(sampled) - 1)
                for sp, (x, y, z, size, tilt) in zip(spline.points, sampled):
                    if shift is not None:
                        x += shift[0]
                        y += shift[1]
                        z += shift[2]
                    sp.co = (x, y, z, 1.0)
                    sp.radius = float(size)
                    if hasattr(sp, "tilt"):
                        sp.tilt = math.radians(float(tilt))
                spline.use_cyclic_u = closed
    return cu


def _s3d_items_noise_material(bpy, name, item):
    params = item.get("primitive_params") or {}
    mat = bpy.data.materials.new(f"{name}_mat")
    mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    nodes.clear()
    out = nodes.new("ShaderNodeOutputMaterial")
    vol = nodes.new("ShaderNodeVolumePrincipled")
    links.new(vol.outputs[0], out.inputs["Volume"])
    coord = nodes.new("ShaderNodeTexCoord")
    mapping = nodes.new("ShaderNodeMapping")
    mapping.inputs["Scale"].default_value = tuple(params.get("scale", [3.0, 3.0, 3.0]))
    offset = params.get("offset", [0.0, 0.0, 0.0])
    evolution = float(params.get("evolution", 0.0))
    mapping.inputs["Location"].default_value = (offset[0], offset[1], offset[2] + evolution)
    links.new(coord.outputs["Object"], mapping.inputs["Vector"])
    noise = nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 1.0
    detail = noise.inputs.get("Detail")
    if detail is not None:
        detail.default_value = max(0.0, min(15.0, float(params.get("complexity", 4.0))))
    links.new(mapping.outputs["Vector"], noise.inputs["Vector"])
    ramp = nodes.new("ShaderNodeValToRGB")
    threshold = float(params.get("threshold", 0.42))
    softness = max(0.002, float(params.get("softness", 0.25)))
    lo = max(0.0, threshold - softness)
    hi = min(1.0, threshold + softness)
    if params.get("invert"):
        lo, hi = 1.0 - hi, 1.0 - lo
    elements = ramp.color_ramp.elements
    elements[0].position = lo
    elements[1].position = hi
    col_a = _s3d_items_color(params.get("color_a", "#ffc8c8c8"))
    col_b = _s3d_items_color(params.get("color_b", "#ffffffff"))
    elements[0].color = (*col_a[:3], 1.0)
    elements[1].color = (*col_b[:3], 1.0)
    links.new(noise.outputs["Fac"], ramp.inputs["Fac"])
    links.new(ramp.outputs["Color"], vol.inputs["Color"])
    density = max(0.0, float(params.get("density", 2.0)))
    vol.inputs["Density"].default_value = density
    strength = max(0.0, float(params.get("emission_strength", 0.0)))
    em_sock = _s3d_items_socket(vol, "Emission Color")
    if em_sock is not None:
        links.new(ramp.outputs["Color"], em_sock)
    em_strength = _s3d_items_socket(vol, "Emission Strength")
    if em_strength is not None:
        em_strength.default_value = strength
    mat.diffuse_color = col_a
    return mat


def _s3d_items_parse_parts(value):
    if not value:
        return None
    if isinstance(value, dict):
        hidden = {str(x) for x in value.get("hidden", []) if isinstance(x, str) and x.strip()}
        renamed = {
            str(k): str(v) for k, v in (value.get("renamed") or {}).items()
            if isinstance(k, str) and k.strip() and isinstance(v, str) and v.strip()
        }
        transforms = {}
        for key, arr in (value.get("transforms") or {}).items():
            if isinstance(key, str) and key.strip() and isinstance(arr, (list, tuple)) and len(arr) >= 9:
                try:
                    vals = [float(x) for x in arr[:9]]
                except (TypeError, ValueError):
                    continue
                if all(math.isfinite(x) for x in vals):
                    transforms[key] = vals
        return hidden, renamed, transforms
    if isinstance(value, str):
        text = value.strip()
        if text.startswith("IPRT1:"):
            text = text[6:]
        try:
            data = json.loads(text)
        except (ValueError, TypeError):
            return None
        if not isinstance(data, dict):
            return None
        hidden = {x for x in (data.get("h") or []) if isinstance(x, str) and x.strip()}
        renamed = {
            str(k): str(v) for k, v in (data.get("r") or {}).items()
            if isinstance(k, str) and k.strip() and isinstance(v, str) and v.strip()
        }
        transforms = {}
        for key, arr in (data.get("t") or {}).items():
            if isinstance(key, str) and key.strip() and isinstance(arr, (list, tuple)) and len(arr) >= 9:
                try:
                    vals = [float(x) for x in arr[:9]]
                except (TypeError, ValueError):
                    continue
                if all(math.isfinite(x) for x in vals):
                    transforms[key] = vals
        return hidden, renamed, transforms
    return None


def _s3d_items_name_variants(name):
    result = set()
    if not isinstance(name, str) or not name:
        return result
    result.add(name)
    stripped = name.strip()
    if stripped:
        result.add(stripped)
    if "." in name:
        base, suffix = name.rsplit(".", 1)
        if suffix.isdigit() and base:
            result.add(base)
    return result


def _s3d_items_apply_parts(bpy, objects, value):
    parsed = _s3d_items_parse_parts(value)
    if parsed is None:
        return
    hidden, renamed, transforms = parsed
    meshes = [obj for obj in objects if obj.type == "MESH"]
    hidden_objs = set()
    if hidden:
        for obj in meshes:
            keys = _s3d_items_name_variants(obj.name) | _s3d_items_name_variants(obj.data.name)
            if keys & hidden:
                obj.hide_render = True
                obj.hide_viewport = True
                hidden_objs.add(obj)
        for obj in meshes:
            if obj in hidden_objs:
                continue
            materials = list(obj.data.materials)
            if not materials:
                continue
            hidx = {
                index for index, mat in enumerate(materials)
                if mat is not None and (_s3d_items_name_variants(mat.name) & hidden)
            }
            if not hidx:
                continue
            if len(hidx) == len(materials):
                obj.hide_render = True
                obj.hide_viewport = True
                hidden_objs.add(obj)
                continue
            if obj.data.shape_keys is not None:
                continue
            import bmesh
            bm = bmesh.new()
            bm.from_mesh(obj.data)
            faces = [face for face in bm.faces if face.material_index in hidx]
            if faces:
                bmesh.ops.delete(bm, geom=faces, context='FACES')
            bm.to_mesh(obj.data)
            bm.free()
            obj.data.update()
            if len(obj.data.polygons) == 0:
                obj.hide_render = True
                obj.hide_viewport = True
                hidden_objs.add(obj)
    if renamed:
        for obj in meshes:
            keys = _s3d_items_name_variants(obj.name) | _s3d_items_name_variants(obj.data.name)
            for key in keys & set(renamed):
                new_name = renamed[key]
                if new_name and new_name != obj.name:
                    obj.name = new_name
                break
            for mat in obj.data.materials:
                if mat is None:
                    continue
                for key in _s3d_items_name_variants(mat.name) & set(renamed):
                    new_name = renamed[key]
                    if new_name and new_name != mat.name:
                        mat.name = new_name
                    break
    if transforms:
        from mathutils import Euler, Matrix
        for key, arr in transforms.items():
            matching = []
            for obj in meshes:
                keys = _s3d_items_name_variants(obj.name) | _s3d_items_name_variants(obj.data.name)
                for mat in obj.data.materials:
                    if mat is not None:
                        keys |= _s3d_items_name_variants(mat.name)
                if key in keys:
                    matching.append(obj)
            if not matching:
                continue
            _s3d_items_update(bpy)
            bounds = _s3d_items_bounds(matching)
            if bounds is None:
                pivot = (0.0, 0.0, 0.0)
            else:
                lo, hi = bounds
                pivot = ((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5)
            pos, rot, scale = arr[0:3], arr[3:6], arr[6:9]
            rot_m = Euler(
                (math.radians(rot[0]), math.radians(rot[1]), math.radians(rot[2])), 'XYZ'
            ).to_matrix().to_4x4()
            scale_m = Matrix.Diagonal((scale[0], scale[1], scale[2], 1.0))
            transform = (
                Matrix.Translation((pivot[0] + pos[0], pivot[1] + pos[1], pivot[2] + pos[2]))
                @ rot_m @ scale_m
                @ Matrix.Translation((-pivot[0], -pivot[1], -pivot[2]))
            )
            for obj in matching:
                obj.matrix_world = transform @ obj.matrix_world


def _s3d_items_relink_images(bpy, objects, path):
    from pathlib import Path as _Path
    base = path.parent
    images = set()
    for obj in objects:
        if obj.type != "MESH":
            continue
        for mat in obj.data.materials:
            if mat is None or not mat.use_nodes:
                continue
            for node in mat.node_tree.nodes:
                if node.type == 'TEX_IMAGE' and node.image is not None:
                    images.add(node.image)
    for image in images:
        if image.source != 'FILE' or not image.filepath:
            continue
        raw = image.filepath
        if raw.startswith("//"):
            try:
                raw = bpy.path.abspath(raw)
            except Exception:
                pass
        if _Path(raw).is_file():
            continue
        filename = _Path(raw.replace("\\", "/")).name
        if not filename:
            continue
        for candidate in (
            base / filename,
            base / "textures" / filename,
            base / "Textures" / filename,
            base / "tex" / filename,
            base.parent / "textures" / filename,
            base.parent / "Textures" / filename,
        ):
            if candidate.is_file():
                image.filepath = str(candidate.resolve())
                try:
                    image.reload()
                except Exception:
                    pass
                break


def _s3d_items_find_bsdf(mat):
    if mat is None or not mat.use_nodes:
        return None
    for node in mat.node_tree.nodes:
        if node.type == 'BSDF_PRINCIPLED':
            return node
    return mat.node_tree.nodes.get("Principled BSDF")


def _s3d_items_adjust_material(mat, tint, override, metallic, roughness, emissive_intensity, cull):
    if mat is None:
        return
    if cull and hasattr(mat, "use_backface_culling"):
        mat.use_backface_culling = True
    bsdf = _s3d_items_find_bsdf(mat)
    if bsdf is None:
        return
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    if tint is not None:
        col = _s3d_items_color(tint)
        if col[:3] != (1.0, 1.0, 1.0) or col[3] < 1.0:
            base = _s3d_items_socket(bsdf, "Base Color")
            if base is not None:
                if base.is_linked:
                    src = base.links[0].from_socket
                    mix = nodes.new("ShaderNodeMixRGB")
                    mix.blend_type = 'MULTIPLY'
                    mix.inputs["Fac"].default_value = 1.0
                    mix.inputs["Color2"].default_value = (col[0], col[1], col[2], 1.0)
                    links.new(src, mix.inputs["Color1"])
                    links.new(mix.outputs["Color"], base)
                else:
                    value = base.default_value
                    base.default_value = (value[0] * col[0], value[1] * col[1], value[2] * col[2], value[3])
            if col[3] < 1.0:
                alpha = _s3d_items_socket(bsdf, "Alpha")
                if alpha is not None:
                    if alpha.is_linked:
                        src = alpha.links[0].from_socket
                        mul = nodes.new("ShaderNodeMath")
                        mul.operation = 'MULTIPLY'
                        links.new(src, mul.inputs[0])
                        mul.inputs[1].default_value = col[3]
                        links.new(mul.outputs[0], alpha)
                    else:
                        alpha.default_value *= col[3]
    if override:
        for name, value in (("Metallic", metallic), ("Roughness", roughness)):
            sock = _s3d_items_socket(bsdf, name)
            if sock is not None:
                for link in list(sock.links):
                    links.remove(link)
                sock.default_value = float(value)
    if emissive_intensity != 1.0:
        sock = _s3d_items_socket(bsdf, "Emission Strength")
        if sock is not None:
            if sock.is_linked:
                src = sock.links[0].from_socket
                mul = nodes.new("ShaderNodeMath")
                mul.operation = 'MULTIPLY'
                links.new(src, mul.inputs[0])
                mul.inputs[1].default_value = float(emissive_intensity)
                links.new(mul.outputs[0], sock)
            elif sock.default_value > 0.0:
                sock.default_value *= float(emissive_intensity)
    if hasattr(mat, "diffuse_color") and tint is not None:
        mat.diffuse_color = _s3d_items_color(tint)


def _s3d_items_apply_model_materials(bpy, meshes, item, image):
    tint = item.get("tint")
    override = bool(item.get("material_override", False))
    metallic = item.get("metallic", 0.0)
    roughness = item.get("roughness", 0.5)
    emissive_intensity = item.get("emissive_intensity", 1.0)
    cull = bool(item.get("cull_backface", False))
    replace = "texture" in item or "color" in item or "image" in item
    if replace:
        raw_color = item.get("color")
        if raw_color is None and tint is not None:
            raw_color = tint
        color = _s3d_items_color(raw_color) if raw_color is not None else None
        mat = _s3d_items_material(
            bpy, item.get("name", "model"), color, roughness, metallic,
            bool(item.get("unlit", False)), image=image,
            emissive=item.get("emissive"), emissive_intensity=emissive_intensity,
            transmission=item.get("transmission", 0.0), ior=item.get("ior", 1.45),
            cull_backface=cull,
        )
        for mesh_obj in meshes:
            if mesh_obj.data.materials:
                for index in range(len(mesh_obj.data.materials)):
                    mesh_obj.data.materials[index] = mat
            else:
                mesh_obj.data.materials.append(mat)
    else:
        seen = set()
        for mesh_obj in meshes:
            for mat in mesh_obj.data.materials:
                if mat is None or mat in seen:
                    continue
                seen.add(mat)
                _s3d_items_adjust_material(
                    mat, tint, override, metallic, roughness, emissive_intensity, cull
                )
                bsdf = _s3d_items_find_bsdf(mat) if item.get('unlit') else None
                if bsdf:
                    # Preserve imported textures and alpha rather than replacing the material.
                    base = bsdf.inputs['Base Color']
                    emission = bsdf.inputs['Emission Color']
                    if base.is_linked:
                        mat.node_tree.links.new(base.links[0].from_socket, emission)
                    else:
                        emission.default_value = base.default_value
                    for key, value in [('Base Color',(0,0,0,1)), ('Emission Strength',1),
                                       ('Specular IOR Level',0), ('Metallic',0)]:
                        slot = bsdf.inputs[key]
                        for link in list(slot.links):
                            mat.node_tree.links.remove(link)
                        slot.default_value = value


def _s3d_items_embedded_material(bpy, name, data):
    def linear(c):
        c = max(0.0, min(1.0, float(c)))
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    base = data.get("base_color")
    if not isinstance(base, list) or len(base) != 4:
        base = [1.0, 1.0, 1.0, 1.0]
    alpha = 1.0 if data.get("force_opaque") else max(0.0, min(1.0, float(base[3])))
    color = tuple(max(0.0, min(1.0, float(base[i]))) for i in range(3)) + (alpha,)
    emissive = data.get("emissive_color")
    em = None
    em_intensity = 0.0
    if isinstance(emissive, list) and len(emissive) == 4:
        em_intensity = max(0.0, float(emissive[3]))
        if em_intensity > 0.0 and any(float(emissive[i]) > 0.0 for i in range(3)):
            em = [linear(emissive[0]), linear(emissive[1]), linear(emissive[2])]
    return _s3d_items_material(
        bpy, name, color,
        max(0.04, min(1.0, float(data.get("roughness", 0.5)))),
        max(0.0, min(1.0, float(data.get("metallic", 0.0)))),
        False, None,
        emissive=em, emissive_intensity=em_intensity,
        transmission=max(0.0, min(1.0, float(data.get("transmission", 0.0)))),
        ior=max(1e-4, float(data.get("ior", 1.5))),
        cull_backface=bool(data.get("cull_backface", False)),
    )


def _s3d_items_embedded_objects(bpy, scene, data, name, axis):
    from mathutils import Matrix

    positions = data["positions"]
    vcount = len(positions) // 3
    faces = data["faces"]
    face_materials = data.get("face_materials") or []
    face_parts = data.get("face_parts") or []
    part_names = data.get("part_names") or []
    face_smooth = data.get("face_smooth") or []
    face_uvs = data.get("face_uvs") or []
    face_normals = data.get("face_normals")
    uvs = data.get("uvs") or []
    materials = data.get("materials") or [{}]

    groups = {}
    for fi, face in enumerate(faces):
        mi = face_materials[fi] if fi < len(face_materials) else 0
        pi = face_parts[fi] if (part_names and fi < len(face_parts)) else 0
        groups.setdefault((pi, mi), []).append(fi)

    objects = []
    for (pi, mi), face_indices in sorted(groups.items()):
        mat_data = materials[mi] if 0 <= mi < len(materials) else {}
        mat_name = mat_data.get("name") if isinstance(mat_data, dict) else None
        if not isinstance(mat_name, str) or not mat_name.strip():
            mat_name = "Material"
        if 0 <= pi < len(part_names) and part_names[pi]:
            obj_name = part_names[pi]
        else:
            obj_name = mat_name

        remap = {}
        verts = []
        local_faces = []
        local_face_src = []
        for fi in face_indices:
            face = faces[fi]
            local_face = []
            for vi in face:
                local = remap.get(vi)
                if local is None:
                    local = len(verts)
                    remap[vi] = local
                    verts.append((positions[vi * 3], positions[vi * 3 + 1], positions[vi * 3 + 2]))
                local_face.append(local)
            local_faces.append(tuple(local_face))
            local_face_src.append(fi)

        mesh = bpy.data.meshes.new(obj_name)
        mesh.from_pydata(verts, [], local_faces)
        mesh.update()

        has_custom = False
        if isinstance(face_normals, list):
            for fi in local_face_src:
                if fi < len(face_normals):
                    fn = face_normals[fi]
                    if isinstance(fn, list) and len(fn) == len(faces[fi]) * 3:
                        has_custom = True
                        break

        face_normals_local = {}
        vert_normals = None
        if has_custom:
            smooth_acc = [[0.0, 0.0, 0.0] for _ in verts]
            any_acc = [[0.0, 0.0, 0.0] for _ in verts]
            for local_face, fi in zip(local_faces, local_face_src):
                n = len(local_face)
                sx = sy = sz = 0.0
                for k in range(n):
                    p0 = verts[local_face[k]]
                    p1 = verts[local_face[(k + 1) % n]]
                    sx += (p0[1] - p1[1]) * (p0[2] + p1[2])
                    sy += (p0[2] - p1[2]) * (p0[0] + p1[0])
                    sz += (p0[0] - p1[0]) * (p0[1] + p1[1])
                length_sq = sx * sx + sy * sy + sz * sz
                if length_sq > 1e-12:
                    inv = 1.0 / math.sqrt(length_sq)
                    face_normal = (sx * inv, sy * inv, sz * inv)
                    weighted = (sx, sy, sz)
                else:
                    face_normal = (0.0, 1.0, 0.0)
                    weighted = face_normal
                face_normals_local[fi] = face_normal
                smooth = bool(face_smooth[fi]) if fi < len(face_smooth) else False
                for local in local_face:
                    for axis_index in range(3):
                        any_acc[local][axis_index] += weighted[axis_index]
                        if smooth:
                            smooth_acc[local][axis_index] += weighted[axis_index]
            vert_normals = []
            for i in range(len(verts)):
                acc = smooth_acc[i]
                length_sq = acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2]
                if length_sq <= 1e-12:
                    acc = any_acc[i]
                    length_sq = acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2]
                if length_sq > 1e-12:
                    inv = 1.0 / math.sqrt(length_sq)
                    vert_normals.append((acc[0] * inv, acc[1] * inv, acc[2] * inv))
                else:
                    vert_normals.append((0.0, 1.0, 0.0))

        uv_layer = mesh.uv_layers.new(name="UVMap")
        custom_normals = [None] * len(mesh.loops) if has_custom else None
        for poly, fi in zip(mesh.polygons, local_face_src):
            face = faces[fi]
            smooth = bool(face_smooth[fi]) if fi < len(face_smooth) else False
            poly.use_smooth = smooth
            fu = face_uvs[fi] if fi < len(face_uvs) and isinstance(face_uvs[fi], list) else []
            fn = None
            if has_custom and isinstance(face_normals, list) and fi < len(face_normals):
                candidate = face_normals[fi]
                if isinstance(candidate, list) and len(candidate) == len(face) * 3:
                    fn = candidate
            for k in range(poly.loop_total):
                loop_index = poly.loop_start + k
                vi = face[k] if k < len(face) else face[-1]
                if k * 2 + 1 < len(fu):
                    u, v = fu[k * 2], fu[k * 2 + 1]
                elif vi * 2 + 1 < len(uvs):
                    u, v = uvs[vi * 2], uvs[vi * 2 + 1]
                else:
                    u = v = 0.0
                uv_layer.data[loop_index].uv = (u, v)
                if custom_normals is not None:
                    if fn is not None and k < len(face):
                        custom_normals[loop_index] = (fn[k * 3], fn[k * 3 + 1], fn[k * 3 + 2])
                    else:
                        local = remap.get(vi, 0)
                        if smooth and vert_normals is not None:
                            custom_normals[loop_index] = vert_normals[local]
                        else:
                            custom_normals[loop_index] = face_normals_local.get(fi, (0.0, 1.0, 0.0))
        if custom_normals is not None:
            mesh.normals_split_custom_set(custom_normals)
        mesh.update()

        mat = _s3d_items_embedded_material(bpy, obj_name, mat_data)
        if mat_data.get("node_graph"):
            iy_material(mat, mat_data["node_graph"], Path(data.get("root", ".")))
        mesh.materials.append(mat)
        obj = bpy.data.objects.new(obj_name, mesh)
        scene.collection.objects.link(obj)
        obj.parent = axis
        obj.matrix_parent_inverse = Matrix.Identity(4)
        if isinstance(mat_data, dict) and not bool(mat_data.get("cast_shadow", True)):
            if hasattr(obj, "visible_shadow"):
                obj.visible_shadow = False
        objects.append(obj)

    edges = data.get("loose_edges") or []
    if edges or (not objects and vcount):
        verts = [(positions[i * 3], positions[i * 3 + 1], positions[i * 3 + 2]) for i in range(vcount)]
        edge_pairs = [(edges[i], edges[i + 1]) for i in range(0, len(edges) - 1, 2)]
        edge_mesh = bpy.data.meshes.new(f"{name}_edges")
        edge_mesh.from_pydata(verts, edge_pairs, [])
        edge_mesh.update()
        edge_obj = bpy.data.objects.new(f"{name}_edges", edge_mesh)
        scene.collection.objects.link(edge_obj)
        edge_obj.parent = axis
        edge_obj.matrix_parent_inverse = Matrix.Identity(4)
        objects.append(edge_obj)
    return objects


def _s3d_items_embedded(bpy, scene, data, name, loc, rot, scale,
                        fit=None, normalize=True, ground=False, unit_scale=100.0):
    from mathutils import Matrix

    decode = globals().get("iy_mesh_decode")
    if decode is not None:
        data = decode(data)
    elif not isinstance(data, dict) or data.get("format") != "iy_mesh_v1":
        raise ValueError("embedded_mesh decoder is unavailable")

    root = bpy.data.objects.new(name, None)
    root.empty_display_size = 0.5
    scene.collection.objects.link(root)
    axis = bpy.data.objects.new(f"{name}_axis", None)
    axis.empty_display_size = 0.1
    scene.collection.objects.link(axis)
    axis.parent = root
    axis.matrix_parent_inverse = Matrix.Identity(4)
    axis.rotation_mode = 'XYZ'
    # Serialized mesh positions are already in the studio Y-up frame.
    axis.rotation_euler = (0.0, 0.0, 0.0)
    objects = _s3d_items_embedded_objects(bpy, scene, data, name, axis)

    final_scale = tuple(scale)
    if fit is not None:
        ref_center = data.get("ref_center") or [0.0, 0.0, 0.0]
        bounds_min = data.get("bounds_min") or [-0.5, -0.5, -0.5]
        ref_scale = data.get("ref_scale", 1.0)
        try:
            ref_scale = float(ref_scale)
        except (TypeError, ValueError):
            ref_scale = 1.0
        if not math.isfinite(ref_scale) or ref_scale <= 1e-9:
            ref_scale = 1.0
        if fit == "normalize":
            factor = 2.0 * ref_scale
        elif fit == "unit":
            factor = float(unit_scale) / 100.0
        else:
            factor = 1.0
        if ground:
            pivot = (ref_center[0], bounds_min[1], ref_center[2])
        elif normalize:
            pivot = (ref_center[0], ref_center[1], ref_center[2])
        else:
            pivot = (0.0, 0.0, 0.0)
        axis.location = (-pivot[0], -pivot[1], -pivot[2])
        final_scale = (scale[0] * factor, scale[1] * factor, scale[2] * factor)
    _s3d_items_transform(root, loc, rot, final_scale)
    return root, objects


def _s3d_items_import(bpy, scene, path, name, loc, rot, scale,
                      fit=None, normalize=True, ground=False, unit_scale=100.0,
                      part_visibility=None):
    from mathutils import Matrix

    ext = path.suffix.lower()
    before = set(bpy.data.objects)
    prefs = bpy.context.preferences.filepaths
    prev_auto = prefs.use_scripts_auto_execute
    prefs.use_scripts_auto_execute = False
    try:
        if ext in (".glb", ".gltf", ".vrm"):
            bpy.ops.import_scene.gltf(filepath=str(path))
        elif ext == ".obj":
            bpy.ops.wm.obj_import(filepath=str(path))
        elif ext == ".fbx":
            bpy.ops.import_scene.fbx(filepath=str(path))
        elif ext in (".pmx", ".pmd"):
            _studio_enable_mmd_tools()
            bpy.ops.mmd_tools.import_model(filepath=str(path))
        elif ext == ".stl":
            if hasattr(bpy.ops.wm, "stl_import"):
                bpy.ops.wm.stl_import(filepath=str(path))
            else:
                bpy.ops.import_mesh.stl(filepath=str(path))
        elif ext == ".ply":
            if hasattr(bpy.ops.wm, "ply_import"):
                bpy.ops.wm.ply_import(filepath=str(path))
            else:
                bpy.ops.import_mesh.ply(filepath=str(path))
        elif ext == ".3mf":
            raise ValueError("3MF importer unavailable in Blender")
        else:
            raise ValueError(f"unsupported model extension: {ext}")
    except AttributeError as exc:
        raise ValueError(f"model importer unavailable for {ext}: {exc}") from None
    except RuntimeError as exc:
        raise ValueError(f"model import failed for {path}: {exc}") from None
    finally:
        prefs.use_scripts_auto_execute = prev_auto

    new_objs = [o for o in bpy.data.objects if o not in before]
    if not new_objs:
        raise ValueError(f"model import produced no objects: {path}")

    root = bpy.data.objects.new(name, None)
    root.empty_display_size = 0.5
    scene.collection.objects.link(root)
    axis = bpy.data.objects.new(f"{name}_axis", None)
    axis.empty_display_size = 0.1
    scene.collection.objects.link(axis)
    axis.parent = root
    axis.matrix_parent_inverse = Matrix.Identity(4)
    axis.rotation_mode = 'XYZ'
    # Blender importers convert models to Z-up; the studio scene is Y-up with +Z front.
    axis.rotation_euler = (-math.pi * 0.5, 0.0, 0.0)
    for obj in new_objs:
        if obj.name not in scene.objects:
            try:
                scene.collection.objects.link(obj)
            except RuntimeError:
                pass
    for obj in new_objs:
        if obj.parent is None:
            obj.parent = axis
            obj.matrix_parent_inverse = Matrix.Identity(4)
    _s3d_items_update(bpy)
    _s3d_items_relink_images(bpy, new_objs, path)

    bounds = _s3d_items_bounds(new_objs) if fit is not None else None
    if part_visibility:
        _s3d_items_apply_parts(bpy, new_objs, part_visibility)

    final_scale = tuple(scale)
    if fit is not None and bounds is not None:
        lo, hi = bounds
        max_dim = max(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2])
        if fit == "normalize" and max_dim > 1e-9:
            factor = 3.0 / max_dim
        elif fit == "unit":
            factor = unit_scale / 100.0
        else:
            factor = 1.0
        center = ((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5)
        if ground:
            pivot = (center[0], lo[1], center[2])
        elif normalize:
            pivot = center
        else:
            pivot = (0.0, 0.0, 0.0)
        axis.location = (-pivot[0], -pivot[1], -pivot[2])
        final_scale = (scale[0] * factor, scale[1] * factor, scale[2] * factor)

    _s3d_items_transform(root, loc, rot, final_scale)
    return root, new_objs

def _s3d_items_modifiers(obj, specs):
    if not isinstance(specs, list):
        raise ValueError("modifiers must be a list of objects")
    for spec in specs:
        if not isinstance(spec, dict) or not isinstance(spec.get("type"), str) or not spec["type"]:
            raise ValueError("each modifier must be an object with a string 'type'")
        mtype = spec["type"]
        if mtype == 'NODES' and 'graph' in spec:
            iy_geometry(obj, spec['graph'])
            continue
        mname = spec.get("name") or mtype.title()
        if not isinstance(mname, str):
            raise ValueError("modifier name must be a string")
        try:
            mod = obj.modifiers.new(name=mname, type=mtype)
        except (TypeError, RuntimeError) as exc:
            raise ValueError(f"invalid modifier {mtype!r} on {obj.name!r}: {exc}") from None
        if mod is None:
            raise ValueError(f"modifier type not supported on {obj.name!r}: {mtype!r}")
        for key, value in spec.items():
            if key in ("type", "name"):
                continue
            if not hasattr(mod, key):
                raise ValueError(f"modifier {mtype!r} has no property {key!r}")
            try:
                setattr(mod, key, value)
            except (TypeError, ValueError, AttributeError) as exc:
                raise ValueError(f"invalid value for {mtype}.{key}: {exc}") from None


def _s3d_items_keyframes(obj, frames):
    if not isinstance(frames, list):
        raise ValueError("keyframes must be a list of objects")
    for kf in frames:
        if not isinstance(kf, dict):
            raise ValueError("each keyframe must be an object")
        frame = _s3d_items_number(kf.get("frame"), "keyframes.frame")
        channels = [k for k in ("location", "rotation", "scale") if k in kf]
        if not channels:
            raise ValueError("keyframe needs location, rotation and/or scale")
        for ch in channels:
            if ch == "location":
                obj.location = _s3d_items_vec(kf[ch], 3, "keyframes.location")
                data_path = "location"
            elif ch == "rotation":
                obj.rotation_euler = tuple(
                    math.radians(a) for a in _s3d_items_vec(kf[ch], 3, "keyframes.rotation")
                )
                data_path = "rotation_euler"
            else:
                obj.scale = _s3d_items_vec(kf[ch], 3, "keyframes.scale", scalar=True)
                data_path = "scale"
            obj.keyframe_insert(data_path=data_path, frame=frame)


def studio_items(scene, spec):
    """Build native Blender objects for spec['items']; returns None."""
    import bpy

    if scene is None or not hasattr(scene, "collection"):
        raise ValueError("scene must be a Blender scene")
    if not isinstance(spec, dict) or not isinstance(spec.get("items"), list):
        raise ValueError("spec['items'] must be a list")

    spec_z = _s3d_items_number(spec.get("z", 0.0), "z")

    for idx, item in enumerate(spec["items"]):
        if not isinstance(item, dict):
            raise ValueError(f"items[{idx}] must be an object")
        unknown = set(item) - _S3D_ITEMS_KEYS
        if unknown:
            raise ValueError(f"items[{idx}] has unknown keys: {sorted(unknown)}")
        kind = item.get("type")
        if kind not in _S3D_ITEMS_TYPES:
            raise ValueError(f"items[{idx}].type must be one of {_S3D_ITEMS_TYPES}")
        name = item.get("name", f"item_{idx}")
        if not isinstance(name, str) or not name:
            raise ValueError(f"items[{idx}].name must be a non-empty string")

        loc = list(_s3d_items_vec(item.get("location", (0.0, 0.0, 0.0)), 3, "location"))
        rot = _s3d_items_vec(item.get("rotation", (0.0, 0.0, 0.0)), 3, "rotation")
        scale = _s3d_items_vec(item.get("scale", (1.0, 1.0, 1.0)), 3, "scale", scalar=True)
        z = _s3d_items_number(item.get("z", item.get("svvm_z", spec_z)), "z")
        loc[2] += z

        color = _s3d_items_color(item["color"]) if "color" in item else None
        roughness = _s3d_items_number(item.get("roughness", 0.5), "roughness")
        metallic = _s3d_items_number(item.get("metallic", 0.0), "metallic")
        if not 0.0 <= roughness <= 1.0:
            raise ValueError("roughness must be in 0..1")
        if not 0.0 <= metallic <= 1.0:
            raise ValueError("metallic must be in 0..1")
        unlit = item.get("unlit", False)
        if not isinstance(unlit, bool):
            raise ValueError("unlit must be true/false")
        billboard = item.get("billboard", False)
        if not isinstance(billboard, bool):
            raise ValueError("billboard must be true/false")

        image = None
        if "image" in item:
            image = bpy.data.images.load(str(_s3d_items_path(item["image"], "image")), check_existing=True)
        texture_image = None
        if "texture" in item:
            texture_image = bpy.data.images.load(str(_s3d_items_path(item["texture"], "texture")), check_existing=True)
        mesh_image = texture_image if texture_image is not None else image
        modifiers = item.get("modifiers")
        keyframes = item.get("keyframes")
        material_extra = dict(
            emissive=item.get("emissive"),
            emissive_intensity=item.get("emissive_intensity", 0.0),
            transmission=item.get("transmission", 0.0),
            ior=item.get("ior", 1.45),
            cull_backface=bool(item.get("cull_backface", False)),
        )

        if kind == "model":
            fit = item.get("model_fit")
            if item.get("embedded_mesh") is not None:
                obj, new_objs = _s3d_items_embedded(
                    bpy, scene, item["embedded_mesh"], name, loc, rot, scale,
                    fit=fit,
                    normalize=bool(item.get("normalize_size", fit == "normalize")),
                    ground=bool(item.get("ground_to_origin", False)),
                    unit_scale=_s3d_items_number(item.get("unit_scale", 100.0), "unit_scale"),
                )
                if item.get("part_visibility"):
                    _s3d_items_apply_parts(bpy, new_objs, item["part_visibility"])
                meshes = [o for o in new_objs if o.type == "MESH"]
                _s3d_items_apply_model_materials(bpy, meshes, item, mesh_image)
                if modifiers is not None:
                    for mesh_obj in meshes:
                        _s3d_items_modifiers(mesh_obj, modifiers)
            else:
                if "path" not in item:
                    raise ValueError("model item requires 'path' or 'embedded_mesh'")
                path = _s3d_items_path(item["path"], "path")
                if path.suffix.lower() not in _S3D_ITEMS_MODEL_EXTS:
                    raise ValueError(f"unsupported model extension: {path.suffix}")
                obj, new_objs = _s3d_items_import(
                    bpy, scene, path, name, loc, rot, scale,
                    fit=fit,
                    normalize=bool(item.get("normalize_size", fit == "normalize")),
                    ground=bool(item.get("ground_to_origin", False)),
                    unit_scale=_s3d_items_number(item.get("unit_scale", 100.0), "unit_scale"),
                    part_visibility=item.get("part_visibility"),
                )
                meshes = [o for o in new_objs if o.type == "MESH"]
                if fit is not None:
                    _s3d_items_apply_model_materials(bpy, meshes, item, mesh_image)
                elif color is not None or "roughness" in item or "metallic" in item or unlit or mesh_image is not None:
                    mat = _s3d_items_material(
                        bpy, name, color, roughness, metallic, unlit, mesh_image, **material_extra
                    )
                    for mesh_obj in meshes:
                        if mesh_obj.data.materials:
                            for i in range(len(mesh_obj.data.materials)):
                                mesh_obj.data.materials[i] = mat
                        else:
                            mesh_obj.data.materials.append(mat)
                if modifiers is not None:
                    for mesh_obj in meshes:
                        _s3d_items_modifiers(mesh_obj, modifiers)
        elif kind == "primitive":
            pkind = item.get("primitive")
            if not isinstance(pkind, str) or not pkind:
                raise ValueError("primitive item requires a string 'primitive'")
            params = item.get("primitive_params", {})
            if not isinstance(params, dict):
                raise ValueError("primitive_params must be an object")
            if pkind == "bezier":
                cu = _s3d_items_bezier_curve(
                    bpy, name, params, ground=bool(item.get("ground_to_origin", False))
                )
                cu.materials.append(_s3d_items_material(
                    bpy, name, color, roughness, metallic, False, mesh_image, **material_extra
                ))
                obj = bpy.data.objects.new(name, cu)
                scene.collection.objects.link(obj)
            else:
                if pkind == "noise3d":
                    mesh = _s3d_items_primitive_mesh(
                        bpy, name, "cube",
                        {"segments": 24, "rings": 16, "subdivisions": 2, "tube_radius": 0.35, "smooth": False},
                    )
                    mesh.materials.append(_s3d_items_noise_material(bpy, name, item))
                else:
                    mesh = _s3d_items_primitive_mesh(bpy, name, pkind, params)
                    mesh.materials.append(_s3d_items_material(
                        bpy, name, color, roughness, metallic, False, mesh_image, **material_extra
                    ))
                if item.get("ground_to_origin"):
                    _s3d_items_ground_mesh(mesh)
                obj = bpy.data.objects.new(name, mesh)
                scene.collection.objects.link(obj)
            if item.get("part_visibility"):
                _s3d_items_apply_parts(bpy, [obj], item["part_visibility"])
            _s3d_items_transform(obj, loc, rot, scale)
            if modifiers is not None:
                _s3d_items_modifiers(obj, modifiers)
        elif kind == "text":
            if not isinstance(item.get("text"), str):
                raise ValueError("text item requires a string 'text'")
            extrude = _s3d_items_number(item.get("extrude", 0.0), "extrude")
            cu = bpy.data.curves.new(name, type='FONT')
            cu.body = item["text"]
            cu.extrude = extrude
            cu.align_x = 'CENTER'
            cu.align_y = 'CENTER'
            cu.materials.append(_s3d_items_material(
                bpy, name, color, roughness, metallic, unlit, mesh_image, **material_extra
            ))
            obj = bpy.data.objects.new(name, cu)
            scene.collection.objects.link(obj)
            _s3d_items_transform(obj, loc, rot, scale)
            if modifiers is not None:
                _s3d_items_modifiers(obj, modifiers)
        else:
            mesh = _s3d_items_mesh(bpy, name, kind)
            mesh.materials.append(_s3d_items_material(
                bpy, name, color, roughness, metallic, unlit, mesh_image, **material_extra
            ))
            obj = bpy.data.objects.new(name, mesh)
            scene.collection.objects.link(obj)
            _s3d_items_transform(obj, loc, rot, scale)
            if modifiers is not None:
                _s3d_items_modifiers(obj, modifiers)
        if billboard:
            con = obj.constraints.new('TRACK_TO')
            con.target = scene.camera
            con.track_axis = 'TRACK_Z'
            con.up_axis = 'UP_Y'
        if keyframes is not None:
            _s3d_items_keyframes(obj, keyframes)

    return None
