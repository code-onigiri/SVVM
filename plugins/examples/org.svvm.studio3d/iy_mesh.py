"""Iyahon EditableMesh EmbeddedMeshData decoder (pure Python, no bpy).

Upstream serializes EditableMesh as ``IMSH1:`` + JSON (see
Viewport3D/Modeling/EditableMesh.cs).  This module also accepts raw JSON,
gzip/zlib bytes, and base64-wrapped gzip/zlib JSON with bounded sizes so a
malformed or oversized embedded payload cannot exhaust the Blender process.
"""

import base64
import gzip
import io
import json
import math
import zlib

_IYMESH_FORMAT = "iy_mesh_v1"
_IYMESH_MAX_SOURCE = 32 * 1024 * 1024
_IYMESH_MAX_DECODED = 64 * 1024 * 1024
_IYMESH_MAX_VERTICES = 2_000_000
_IYMESH_MAX_FACES = 2_000_000
_IYMESH_MAX_CORNERS = 8_000_000
_IYMESH_MAX_MATERIALS = 4096
_IYMESH_MAX_PARTS = 4096


def _iymesh_finite(value, default=None):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return default
    number = float(value)
    return number if math.isfinite(number) else default


def _iymesh_number(value, default, low=None, high=None):
    number = _iymesh_finite(value, default)
    if low is not None and number < low:
        number = low
    if high is not None and number > high:
        number = high
    return number


def _iymesh_bool(value, default=False):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return value != 0
    return default


def _iymesh_int(value, default=None):
    if isinstance(value, bool):
        return default
    if isinstance(value, int):
        return value
    if isinstance(value, float) and math.isfinite(value) and value.is_integer():
        return int(value)
    return default


def _iymesh_float_list(value, what, limit):
    if value is None:
        return []
    if not isinstance(value, list):
        raise ValueError(f"EmbeddedMeshData {what} must be a list")
    if len(value) > limit:
        raise ValueError(f"EmbeddedMeshData {what} exceeds size limit")
    result = []
    for entry in value:
        number = _iymesh_finite(entry)
        if number is None:
            raise ValueError(f"EmbeddedMeshData {what} contains a non-finite number")
        result.append(number)
    return result


def _iymesh_gunzip(raw):
    if len(raw) > _IYMESH_MAX_SOURCE:
        raise ValueError("EmbeddedMeshData exceeds source size limit")
    try:
        with gzip.GzipFile(fileobj=io.BytesIO(raw)) as stream:
            data = stream.read(_IYMESH_MAX_DECODED + 1)
    except (OSError, EOFError, zlib.error) as exc:
        raise ValueError(f"EmbeddedMeshData gzip: {exc}") from exc
    if len(data) > _IYMESH_MAX_DECODED:
        raise ValueError("EmbeddedMeshData exceeds decompressed size limit")
    return data


def _iymesh_inflate(raw):
    if len(raw) > _IYMESH_MAX_SOURCE:
        raise ValueError("EmbeddedMeshData exceeds source size limit")
    try:
        stream = zlib.decompressobj()
        data = stream.decompress(raw, _IYMESH_MAX_DECODED + 1)
        if len(data) > _IYMESH_MAX_DECODED or stream.unconsumed_tail:
            raise ValueError("EmbeddedMeshData exceeds decompressed size limit")
        data += stream.flush(_IYMESH_MAX_DECODED + 1 - len(data))
    except zlib.error as exc:
        raise ValueError(f"EmbeddedMeshData zlib: {exc}") from exc
    if len(data) > _IYMESH_MAX_DECODED:
        raise ValueError("EmbeddedMeshData exceeds decompressed size limit")
    return data


def _iymesh_to_text(data):
    if isinstance(data, memoryview):
        data = data.tobytes()
    if isinstance(data, bytearray):
        data = bytes(data)
    if isinstance(data, bytes):
        if len(data) > _IYMESH_MAX_SOURCE:
            raise ValueError("EmbeddedMeshData exceeds source size limit")
        if data[:2] == b"\x1f\x8b":
            data = _iymesh_gunzip(data)
        elif data[:1] not in (b"{", b"[") and len(data) > 1:
            try:
                data = _iymesh_inflate(data)
            except ValueError:
                pass
        try:
            text = data.decode("utf-8-sig")
        except UnicodeDecodeError as exc:
            raise ValueError("EmbeddedMeshData is not UTF-8") from exc
    elif isinstance(data, str):
        if len(data) > _IYMESH_MAX_SOURCE:
            raise ValueError("EmbeddedMeshData exceeds source size limit")
        text = data
    else:
        raise ValueError("EmbeddedMeshData must be text or bytes")
    text = text.strip()
    if text.startswith("IMSH1:"):
        text = text[6:].strip()
    if not text:
        raise ValueError("EmbeddedMeshData is empty")
    if text[0] not in "{[":
        compact = "".join(text.split())
        if compact and len(compact) % 4 == 0:
            try:
                raw = base64.b64decode(compact, validate=True)
            except (ValueError, TypeError):
                raw = None
            if raw:
                try:
                    if raw[:2] == b"\x1f\x8b":
                        raw = _iymesh_gunzip(raw)
                    else:
                        try:
                            raw = _iymesh_inflate(raw)
                        except ValueError:
                            pass
                    if len(raw) > _IYMESH_MAX_DECODED:
                        raise ValueError("EmbeddedMeshData exceeds decompressed size limit")
                    candidate = raw.decode("utf-8-sig").strip()
                except (UnicodeDecodeError, ValueError):
                    candidate = ""
                if candidate.startswith("IMSH1:"):
                    candidate = candidate[6:].strip()
                if candidate[:1] in ("{", "["):
                    text = candidate
    if len(text.encode("utf-8")) > _IYMESH_MAX_DECODED:
        raise ValueError("EmbeddedMeshData exceeds decoded size limit")
    return text


def _iymesh_parse_dto(dto):
    if not isinstance(dto, dict):
        raise ValueError("EmbeddedMeshData must be a JSON object")
    p = _iymesh_float_list(dto.get("p"), "positions", _IYMESH_MAX_VERTICES * 3)
    if len(p) % 3:
        raise ValueError("EmbeddedMeshData positions are not a multiple of 3")
    vcount = len(p) // 3
    u = _iymesh_float_list(dto.get("u"), "uvs", _IYMESH_MAX_VERTICES * 2)
    uvs = []
    for i in range(vcount):
        uvs.append(u[i * 2] if i * 2 < len(u) else 0.0)
        uvs.append(u[i * 2 + 1] if i * 2 + 1 < len(u) else 0.0)

    raw_materials = dto.get("m")
    if raw_materials is not None and not isinstance(raw_materials, list):
        raise ValueError("EmbeddedMeshData materials must be a list")
    if raw_materials and len(raw_materials) > _IYMESH_MAX_MATERIALS:
        raise ValueError("EmbeddedMeshData materials exceed size limit")
    materials = []
    if raw_materials:
        for i, entry in enumerate(raw_materials):
            if not isinstance(entry, dict):
                raise ValueError("EmbeddedMeshData material must be an object")
            name = entry.get("n")
            if not isinstance(name, str) or not name.strip():
                name = f"Material.{i:03d}"
            base = entry.get("bc")
            if not isinstance(base, list) or len(base) != 4:
                base = [1.0, 1.0, 1.0, 1.0]
            base = [
                _iymesh_number(base[0], 1.0, 0.0, 1.0),
                _iymesh_number(base[1], 1.0, 0.0, 1.0),
                _iymesh_number(base[2], 1.0, 0.0, 1.0),
                _iymesh_number(base[3], 1.0, 0.0, 1.0),
            ]
            emissive = entry.get("ec")
            if not isinstance(emissive, list) or len(emissive) != 4:
                emissive = [0.0, 0.0, 0.0, 0.0]
            emissive = [
                _iymesh_number(emissive[0], 0.0, 0.0, 1.0),
                _iymesh_number(emissive[1], 0.0, 0.0, 1.0),
                _iymesh_number(emissive[2], 0.0, 0.0, 1.0),
                max(0.0, _iymesh_number(emissive[3], 0.0)),
            ]
            source_part = _iymesh_int(entry.get("sp"), i)
            if source_part is None:
                source_part = i
            source_path = entry.get("sf")
            if not isinstance(source_path, str):
                source_path = None
            node_graph = entry.get("ng")
            if not isinstance(node_graph, (dict, list)):
                node_graph = None
            materials.append({
                "name": name,
                "base_color": base,
                "emissive_color": emissive,
                "metallic": _iymesh_number(entry.get("mt"), 0.0, 0.0, 1.0),
                "roughness": _iymesh_number(entry.get("rg"), 0.5, 0.04, 1.0),
                "transmission": _iymesh_number(entry.get("tr"), 0.0, 0.0, 1.0),
                "ior": max(1e-4, _iymesh_number(entry.get("ir"), 1.5)),
                "force_opaque": _iymesh_bool(entry.get("fo"), False),
                "cull_backface": _iymesh_bool(entry.get("cb"), False),
                "cast_shadow": _iymesh_bool(entry.get("cs"), True),
                "source_part_index": source_part,
                "source_path": source_path,
                "node_graph": node_graph,
            })
    else:
        materials.append({
            "name": "Material",
            "base_color": [1.0, 1.0, 1.0, 1.0],
            "emissive_color": [0.0, 0.0, 0.0, 0.0],
            "metallic": 0.0,
            "roughness": 0.5,
            "transmission": 0.0,
            "ior": 1.5,
            "force_opaque": False,
            "cull_backface": False,
            "cast_shadow": True,
            "source_part_index": -1,
            "source_path": None,
            "node_graph": None,
        })
    mat_count = len(materials)

    raw_parts = dto.get("pt")
    part_names = []
    if raw_parts is not None:
        if not isinstance(raw_parts, list):
            raise ValueError("EmbeddedMeshData parts must be a list")
        if len(raw_parts) > _IYMESH_MAX_PARTS:
            raise ValueError("EmbeddedMeshData parts exceed size limit")
        for i, name in enumerate(raw_parts):
            if not isinstance(name, str):
                raise ValueError("EmbeddedMeshData part name must be a string")
            part_names.append(name if name.strip() else f"Part_{i}")
    part_count = len(part_names)

    raw_faces = dto.get("f")
    if raw_faces is None:
        raw_faces = []
    if not isinstance(raw_faces, list):
        raise ValueError("EmbeddedMeshData faces must be a list")
    if len(raw_faces) > _IYMESH_MAX_FACES:
        raise ValueError("EmbeddedMeshData faces exceed size limit")
    raw_fm = dto.get("fm")
    raw_fp = dto.get("fp")
    raw_fs = dto.get("fs")
    raw_fu = dto.get("fu")
    raw_fn = dto.get("fn")
    faces = []
    face_materials = []
    face_parts = []
    face_smooth = []
    face_uvs = []
    face_normals = []
    any_normals = False
    corners = 0
    for fi, entry in enumerate(raw_faces):
        if not isinstance(entry, list) or len(entry) < 3:
            continue
        indices = []
        valid = True
        for value in entry:
            index = _iymesh_int(value)
            if index is None or index < 0 or index >= vcount:
                valid = False
                break
            indices.append(index)
        if not valid:
            continue
        corners += len(indices)
        if corners > _IYMESH_MAX_CORNERS:
            raise ValueError("EmbeddedMeshData face corners exceed size limit")
        faces.append(indices)
        material_index = 0
        if isinstance(raw_fm, list) and fi < len(raw_fm):
            parsed = _iymesh_int(raw_fm[fi], 0)
            material_index = parsed if parsed is not None else 0
        face_materials.append(max(0, min(mat_count - 1, material_index)))
        part_index = 0
        if part_count and isinstance(raw_fp, list) and fi < len(raw_fp):
            parsed = _iymesh_int(raw_fp[fi], 0)
            part_index = parsed if parsed is not None else 0
        face_parts.append(max(0, min(part_count - 1, part_index)) if part_count else 0)
        smooth = False
        if isinstance(raw_fs, list) and fi < len(raw_fs):
            smooth = _iymesh_bool(raw_fs[fi], False)
        face_smooth.append(smooth)
        fu = []
        if isinstance(raw_fu, list) and fi < len(raw_fu):
            raw_uv = raw_fu[fi]
            if raw_uv is not None and not isinstance(raw_uv, list):
                raise ValueError("EmbeddedMeshData face UVs must be a list")
            if isinstance(raw_uv, list):
                fu = _iymesh_float_list(raw_uv, "face UVs", len(indices) * 2 + 1024)
                if len(fu) % 2:
                    fu = fu[:-1]
        face_uvs.append(fu)
        normals = None
        if isinstance(raw_fn, list) and fi < len(raw_fn):
            raw_norm = raw_fn[fi]
            if raw_norm is not None and not isinstance(raw_norm, list):
                raise ValueError("EmbeddedMeshData face normals must be a list")
            if isinstance(raw_norm, list) and len(raw_norm) == len(indices) * 3:
                values = _iymesh_float_list(raw_norm, "face normals", len(indices) * 3)
                normals = []
                for k in range(len(indices)):
                    x, y, z = values[k * 3], values[k * 3 + 1], values[k * 3 + 2]
                    length_sq = x * x + y * y + z * z
                    if length_sq > 1e-10:
                        inv = 1.0 / math.sqrt(length_sq)
                        normals.extend((x * inv, y * inv, z * inv))
                    else:
                        normals.extend((0.0, 1.0, 0.0))
                any_normals = True
        face_normals.append(normals)

    raw_edges = dto.get("le")
    loose_edges = []
    if raw_edges is not None:
        if not isinstance(raw_edges, list):
            raise ValueError("EmbeddedMeshData loose edges must be a list")
        if len(raw_edges) > _IYMESH_MAX_CORNERS * 2:
            raise ValueError("EmbeddedMeshData loose edges exceed size limit")
        for i in range(0, len(raw_edges) - 1, 2):
            a = _iymesh_int(raw_edges[i])
            b = _iymesh_int(raw_edges[i + 1])
            if a is not None and b is not None and a != b and 0 <= a < vcount and 0 <= b < vcount:
                loose_edges.extend((a, b))

    if vcount == 0:
        geom_min = [-0.5, -0.5, -0.5]
        geom_max = [0.5, 0.5, 0.5]
        geom_center = [0.0, 0.0, 0.0]
        geom_scale = 1.0
    else:
        geom_min = [min(p[i] for i in range(axis, len(p), 3)) for axis in range(3)]
        geom_max = [max(p[i] for i in range(axis, len(p), 3)) for axis in range(3)]
        geom_center = [(geom_min[i] + geom_max[i]) * 0.5 for i in range(3)]
        max_extent = max(geom_max[i] - geom_min[i] for i in range(3))
        geom_scale = 1.0 / max_extent if max_extent > 1e-6 else 1.0

    has_ref = _iymesh_bool(dto.get("hr"), False)
    ref_center = [0.0, 0.0, 0.0]
    ref_min = [-0.5, -0.5, -0.5]
    ref_max = [0.5, 0.5, 0.5]
    ref_scale = 1.0
    raw_center = dto.get("rc")
    if isinstance(raw_center, list) and len(raw_center) == 3:
        ref_center = [_iymesh_number(raw_center[i], 0.0) for i in range(3)]
    raw_bounds = dto.get("rb")
    if isinstance(raw_bounds, list) and len(raw_bounds) == 6:
        ref_min = [_iymesh_number(raw_bounds[i], -0.5) for i in range(3)]
        ref_max = [_iymesh_number(raw_bounds[i], 0.5) for i in range(3, 6)]
    ref_scale = _iymesh_number(dto.get("rs"), 1.0)
    if ref_scale <= 1e-6:
        ref_scale = 1.0
    if not has_ref:
        ref_min = geom_min
        ref_max = geom_max
        ref_center = geom_center
        ref_scale = geom_scale

    return {
        "format": _IYMESH_FORMAT,
        "version": _iymesh_int(dto.get("v"), 1) or 1,
        "source_path": dto.get("sf") if isinstance(dto.get("sf"), str) else None,
        "positions": p,
        "uvs": uvs,
        "faces": faces,
        "face_materials": face_materials,
        "face_parts": face_parts,
        "part_names": part_names,
        "face_smooth": face_smooth,
        "face_uvs": face_uvs,
        "face_normals": face_normals if any_normals else None,
        "loose_edges": loose_edges,
        "materials": materials,
        "has_ref_bounds": True,
        "ref_center": ref_center,
        "ref_min": ref_min,
        "ref_max": ref_max,
        "ref_scale": ref_scale,
        "bounds_min": geom_min,
        "bounds_max": geom_max,
        "bounds_center": geom_center,
        "geometry_scale": geom_scale,
    }


def _iymesh_validate_normalized(data):
    positions = data.get("positions")
    faces = data.get("faces")
    materials = data.get("materials")
    if not isinstance(positions, list) or len(positions) % 3:
        raise ValueError("EmbeddedMeshData positions are invalid")
    if len(positions) > _IYMESH_MAX_VERTICES * 3:
        raise ValueError("EmbeddedMeshData positions exceed size limit")
    if not isinstance(faces, list) or len(faces) > _IYMESH_MAX_FACES:
        raise ValueError("EmbeddedMeshData faces are invalid or too large")
    vcount = len(positions) // 3
    corners = 0
    for face in faces:
        if not isinstance(face, list) or len(face) < 3:
            raise ValueError("EmbeddedMeshData face is invalid")
        corners += len(face)
        if corners > _IYMESH_MAX_CORNERS:
            raise ValueError("EmbeddedMeshData face corners exceed size limit")
        for index in face:
            if not isinstance(index, int) or isinstance(index, bool) or index < 0 or index >= vcount:
                raise ValueError("EmbeddedMeshData face index is invalid")
    if not isinstance(materials, list) or not materials or len(materials) > _IYMESH_MAX_MATERIALS:
        raise ValueError("EmbeddedMeshData materials are invalid or too large")
    if not isinstance(data.get("part_names", []), list) or len(data.get("part_names", [])) > _IYMESH_MAX_PARTS:
        raise ValueError("EmbeddedMeshData parts are invalid or too large")
    return data


def iy_mesh_decode(data):
    """Decode upstream EmbeddedMeshData into a JSON-safe normalized mesh dict."""
    if isinstance(data, dict):
        if data.get("format") == _IYMESH_FORMAT:
            return _iymesh_validate_normalized(data)
        dto = data
    else:
        text = _iymesh_to_text(data)
        try:
            dto = json.loads(text)
        except (ValueError, TypeError) as exc:
            raise ValueError(f"EmbeddedMeshData JSON: {exc}") from exc
        if not isinstance(dto, dict):
            raise ValueError("EmbeddedMeshData must be a JSON object")
    return _iymesh_parse_dto(dto)


def iy_mesh_try_decode(data):
    """Like iy_mesh_decode but returns None on invalid/oversized data."""
    try:
        return iy_mesh_decode(data)
    except (ValueError, TypeError):
        return None
