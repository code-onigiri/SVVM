"""SVVM Studio 3D items: builds native, UI-editable Blender objects from spec['items']."""

import math
from pathlib import Path

_S3D_ITEMS_TYPES = ("text", "plane", "cube", "sphere", "model")
_S3D_ITEMS_MODEL_EXTS = (".glb", ".gltf", ".obj", ".fbx", ".pmx")
_S3D_ITEMS_KEYS = frozenset((
    "type", "name", "location", "rotation", "scale", "color", "roughness",
    "metallic", "unlit", "text", "extrude", "image", "path", "billboard",
    "modifiers", "keyframes", "z", "svvm_z",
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


def _s3d_items_material(bpy, name, color, roughness, metallic, unlit, image=None):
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
        bsdf.inputs["Base Color"].default_value = col
        if src is not None:
            links.new(src, bsdf.inputs["Base Color"])
        bsdf.inputs["Roughness"].default_value = roughness
        bsdf.inputs["Metallic"].default_value = metallic
        if tex is not None:
            links.new(alpha, bsdf.inputs["Alpha"])
        elif col[3] < 1.0:
            bsdf.inputs["Alpha"].default_value = col[3]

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


def _s3d_items_import(bpy, scene, path, name, loc, rot, scale):
    from mathutils import Matrix

    ext = path.suffix.lower()
    before = set(bpy.data.objects)
    prefs = bpy.context.preferences.filepaths
    prev_auto = prefs.use_scripts_auto_execute
    prefs.use_scripts_auto_execute = False
    try:
        if ext in (".glb", ".gltf"):
            bpy.ops.import_scene.gltf(filepath=str(path))
        elif ext == ".obj":
            bpy.ops.wm.obj_import(filepath=str(path))
        elif ext == ".fbx":
            bpy.ops.import_scene.fbx(filepath=str(path))
        elif ext == ".pmx":
            _studio_enable_mmd_tools()
            bpy.ops.mmd_tools.import_model(filepath=str(path))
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
    for obj in new_objs:
        if obj.name not in scene.objects:
            try:
                scene.collection.objects.link(obj)
            except RuntimeError:
                pass
    for obj in new_objs:
        if obj.parent is None:
            obj.parent = root
            obj.matrix_parent_inverse = Matrix.Identity(4)
    _s3d_items_transform(root, loc, rot, scale)
    return root, new_objs


def _s3d_items_modifiers(obj, specs):
    if not isinstance(specs, list):
        raise ValueError("modifiers must be a list of objects")
    for spec in specs:
        if not isinstance(spec, dict) or not isinstance(spec.get("type"), str) or not spec["type"]:
            raise ValueError("each modifier must be an object with a string 'type'")
        mtype = spec["type"]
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
        modifiers = item.get("modifiers")
        keyframes = item.get("keyframes")

        if kind == "model":
            if "path" not in item:
                raise ValueError("model item requires 'path'")
            path = _s3d_items_path(item["path"], "path")
            if path.suffix.lower() not in _S3D_ITEMS_MODEL_EXTS:
                raise ValueError(f"unsupported model extension: {path.suffix}")
            obj, new_objs = _s3d_items_import(bpy, scene, path, name, loc, rot, scale)
            meshes = [o for o in new_objs if o.type == "MESH"]
            if color is not None or "roughness" in item or "metallic" in item or unlit or image is not None:
                mat = _s3d_items_material(bpy, name, color, roughness, metallic, unlit, image)
                for mesh_obj in meshes:
                    if mesh_obj.data.materials:
                        for i in range(len(mesh_obj.data.materials)):
                            mesh_obj.data.materials[i] = mat
                    else:
                        mesh_obj.data.materials.append(mat)
            if modifiers is not None:
                for mesh_obj in meshes:
                    _s3d_items_modifiers(mesh_obj, modifiers)
        elif kind == "text":
            if not isinstance(item.get("text"), str):
                raise ValueError("text item requires a string 'text'")
            extrude = _s3d_items_number(item.get("extrude", 0.0), "extrude")
            cu = bpy.data.curves.new(name, type='FONT')
            cu.body = item["text"]
            cu.extrude = extrude
            cu.align_x = 'CENTER'
            cu.align_y = 'CENTER'
            cu.materials.append(_s3d_items_material(bpy, name, color, roughness, metallic, unlit, image))
            obj = bpy.data.objects.new(name, cu)
            scene.collection.objects.link(obj)
            _s3d_items_transform(obj, loc, rot, scale)
            if modifiers is not None:
                _s3d_items_modifiers(obj, modifiers)
        else:
            mesh = _s3d_items_mesh(bpy, name, kind)
            mesh.materials.append(_s3d_items_material(bpy, name, color, roughness, metallic, unlit, image))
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
