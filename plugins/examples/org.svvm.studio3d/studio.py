"""Host and Blender entry points for the self-contained SVVM Studio 3D package."""
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def layer_spec(timeline, selected, params, frame):
    # SVVM pixels -> Blender units, with Y up and the camera facing -Z.
    width, height = timeline['width'], timeline['height']
    cam = timeline.get('camera') or {}
    focal = cam.get('focal_length', 1000)
    if cam.get('fov'):
        focal = width / (2 * math.tan(math.radians(cam['fov']) / 2))
    def eye(p):
        return [p[0] / 100, -p[1] / 100, (p[2] + focal) / 100]
    camera = dict(location=eye(cam.get('position', [0, 0, 0])), rotation=[0, 0, 0],
                  lens=36 * focal / max(width, height))
    keys = cam.get('keyframes', [])
    if len(keys) == 1:
        camera['location'] = eye(keys[0]['position'])
    elif keys:
        camera['path'] = [dict(frame=k['frame'] - frame, location=eye(k['position']), rotation=[0, 0, 0])
                          for k in keys]
    items = []
    for track in timeline['tracks']:
        if not track.get('visible', True):
            continue
        for clip in track['clips']:
            if clip['id'] not in selected or clip.get('hidden'):
                continue
            scale = clip.get('scale', 100) / 100
            item = dict(name=f"SVVM {clip['id']}", unlit=params['unlit'] or clip.get('unlit', False),
                        color=[1, 1, 1, clip.get('opacity', 100) / 100],
                        location=[clip.get('position_x', 0) / 100, -clip.get('position_y', 0) / 100,
                                  clip.get('depth', {}).get('z', 0) / 100],
                        rotation=[0, params['tilt'], -clip.get('rotation', 0)])
            if clip['kind'] == 'text':
                style = clip.get('text_style') or {}
                size = style.get('font_size', 48)
                alpha = round(style.get('fill_alpha', 255) * item['color'][3])
                item['color'] = f"#{style.get('fill', 0xffffff) & 0xffffff:06x}{alpha:02x}"
                item.update(type='text', text=clip['name'], scale=size * scale / 100,
                            extrude=params['extrude'] / (2 * size))
            elif clip['kind'] == 'image' and clip.get('source'):
                item.update(type='plane', image=clip['source'], scale=scale)
            else:
                raise ValueError('字幕または静止画像を選択してください。')
            items.append(item)
    if not items:
        raise ValueError('表示中の字幕または静止画像を選択してください。')
    return dict(items=items, camera=camera, render=dict(engine='cycles', samples=4))


def build_job(data, root):
    t, p = data['timeline'], data['parameters']
    start, duration = data['frame'], p['duration']
    job = dict(width=t['width'], height=t['height'], fps=[t['frame_rate_num'], t['frame_rate_den']],
               duration=duration, animate=p.get('animate', False), ui=data['command'] == 'edit')
    job['depth_map'] = p.get('depth_map', False)
    if data['command'] == 'iyahon' or (job['ui'] and not p.get('source') and
            any(c.get('ymmp_opaque') for track in t['tracks'] for c in track['clips'])):
        spec = iy_scene(_iy_native(t, set(data.get('selected_clips', []))), job, start, root)
    elif data['command'] == 'layers':
        selected = set(data['selected_clips'])
        spec = layer_spec(t, selected, p, start)
        if len(spec['items']) != len(selected):
            raise ValueError('非表示または存在しないアイテムが含まれています。')
        job['fit'] = {f"SVVM {c['id']}": c.get('native_image_size', False)
                      for track in t['tracks'] for c in track['clips'] if c['id'] in selected and c['kind'] == 'image'}
    elif data['command'] == 'model':
        model = dict(type='model', path=str((root / p['source']).resolve(strict=True)), scale=p['scale'])
        if p['spin']:
            model['keyframes'] = [dict(frame=0, rotation=[0, 0, 0]), dict(frame=duration, rotation=[0, 360, 0])]
            job['animate'] = True
        spec = dict(items=[model], render=dict(engine='cycles', samples=4))
    elif p.get('source'):
        source = (root / p['source']).resolve(strict=True)
        if not source.is_file() or source.suffix.lower() not in ('.json', '.blend', '.ymmp'):
            raise ValueError('3Dシーンは .json、.blend、.ymmp で指定してください。')
        if source.suffix.lower() == '.blend':
            job['blend'] = str(source)
            return job
        spec = json.loads(source.read_text(encoding='utf-8-sig'))
        if source.suffix.lower() == '.ymmp':
            timelines = spec.get('Timelines') or [spec.get('Timeline')]
            index = spec.get('SelectedTimelineIndex', 0)
            if not 0 <= index < len(timelines) or not timelines[index]:
                raise ValueError('YMMP のタイムラインを選択できません。')
            spec = iy_scene(timelines[index], job, start, source.parent)
        if not isinstance(spec, dict) or not isinstance(spec.get('items'), list):
            raise ValueError('シーンには items 配列が必要です。')
    elif job['ui']:
        spec = dict(items=[])
    else:
        raise ValueError('シーンファイルを指定してください。')
    if 'lip_sync' in spec or 'wav' in spec:
        speech = []
        for track in t['tracks']:
            if track.get('muted'):
                continue
            for c in track['clips']:
                if not c.get('voice') or c.get('hidden'):
                    continue
                a = c['start_frame'] - start
                b = min(duration, a + c['duration_frames'])
                if b > max(0, a):
                    speech.append(dict(start=max(0, a), duration=b - max(0, a), character=c['voice']['character']))
        spec.setdefault('speech', speech)
    pose = spec.get('pose')
    if pose and 'video' in pose:
        pose['data'] = studio_pose(root / pose.pop('video'), root / pose.pop('model'))
    job['spec'] = spec
    return job


def blender_main(folder):
    import bpy
    job = json.loads((folder / 'job.json').read_text(encoding='utf-8'))
    if 'blend' in job:
        bpy.ops.wm.open_mainfile(filepath=job['blend'], load_ui=False, use_scripts=False)
    else:
        # Already launched with --factory-startup. Reloading preferences here
        # destroys the current window while Blender is processing its CLI.
        for obj in list(bpy.data.objects):
            bpy.data.objects.remove(obj, do_unlink=True)
    scene = bpy.context.scene
    r = scene.render
    r.resolution_x, r.resolution_y = job['width'], job['height']
    r.resolution_percentage = 100
    num, den = job['fps']
    r.fps = max(1, round(num / den))
    r.fps_base = r.fps * den / num
    if 'blend' not in job:
        scene.frame_start = 0
    scene.frame_end = scene.frame_start + job['duration'] - 1
    if 'spec' in job:
        spec = job['spec']
        studio_items(scene, spec)
        studio_lighting(scene, {k: spec[k] for k in _S3D_LIGHT_TOP_KEYS if k in spec})
        if 'workbench' in spec:
            iy_workbench(scene,spec['workbench'])
        if 'layers' in job:
            iy_bind(scene,job,spec)
        for i, item in enumerate(spec['items']):
            obj = scene.objects[item.get('name', f'item_{i}')]
            if item.get('billboard'):
                obj.constraints[-1].target = scene.camera
            if obj.name in job.get('visibility', {}):
                first, last = job['visibility'][obj.name]
                for part in [obj, *obj.children_recursive]:
                    for tick, hidden in [(0,True), (first,False), (last,True)]:
                        part.hide_render = hidden
                        part.keyframe_insert(data_path='hide_render', frame=tick)
            if obj.name in job.get('rigs', {}):
                shape, local, root, length, markers = job['rigs'][obj.name]
                frame = _IyFrame(local,dict(Length=length,KeyFrames=dict(Frames=markers)),num/den)
                iy_rig(scene,obj,shape,frame,root,spec.get('speech',[]))
            if item['type'] == 'plane' and obj.name in job.get('fit', {}):
                node = next(n for n in obj.active_material.node_tree.nodes if n.type == 'TEX_IMAGE')
                if node.image.source == 'MOVIE':
                    node.image_user.frame_duration = node.image.frame_duration
                    node.image_user.frame_start = job.get('visibility',{}).get(obj.name,[0])[0]
                    node.image_user.use_auto_refresh = True
                w, h = node.image.size
                fit = 1 if job['fit'][obj.name] else min(job['width'] / w, job['height'] / h)
                for vertex in obj.data.vertices:
                    vertex.co.x *= w * fit / 100
                    vertex.co.y *= h * fit / 100
            if item['type'] == 'text' and not item['text'].isascii():
                font = os.environ.get('SVVM_3D_FONT')
                if not font and shutil.which('fc-match'):
                    font = subprocess.check_output(['fc-match', '-f', '%{file}', 'sans:lang=ja'], text=True)
                if not font:
                    raise ValueError('日本語フォントのパスを SVVM_3D_FONT に指定してください。')
                obj.data.font = bpy.data.fonts.load(font, check_existing=True)
        if spec.get('effects'):
            studio_effects(scene, spec)
        if any(key in spec for key in ('lip_sync','wav','blink','vmd','pose')):
            studio_rig(scene, spec)
    scene.frame_set(scene.frame_start)

    def publish():
        if scene.camera is None:
            raise ValueError('カメラを設定してください。')
        r.use_file_extension = True
        r.image_settings.file_format = 'PNG'
        r.image_settings.color_mode = 'RGBA'
        r.image_settings.color_depth = '8'
        (folder / 'count').unlink(missing_ok=True)
        r.filepath = '//render/#####'
        bpy.ops.wm.save_as_mainfile(filepath=str(folder.parent / 'scene.blend'), copy=True, relative_remap=True)
        # Only publish the viewport scene, never execute compositor file outputs from input files.
        r.use_compositing = False
        r.use_sequencer = False
        if job.get('depth_map'):
            studio_depth(scene, folder)
        count = scene.frame_end - scene.frame_start + 1 if job['animate'] else 1
        for i in range(count):
            if job['animate']:
                scene.frame_set(scene.frame_start + i)
            r.filepath = str(folder / f'{i:06}.png')
            if 'FINISHED' not in bpy.ops.render.render(write_still=True):
                raise ValueError('レンダリングを中止しました。')
            if job.get('depth_map'):
                depth, = folder.glob('depth_*.png')
                depth.rename(folder / f'z{i:06}.png')
        (folder / 'count').write_text(str(count))

    if not job['ui']:
        publish()
        return

    class SVVM_OT_publish(bpy.types.Operator):
        bl_idname = 'svvm.publish'
        bl_label = 'SVVM に送る（閉じると反映）'
        def execute(self, context):
            job['animate'] = context.scene.svvm_animation
            publish()
            self.report({'INFO'}, '保存済み。Blender を閉じると新しいプロジェクトを作成します。')
            return {'FINISHED'}

    class SVVM_PT_studio(bpy.types.Panel):
        bl_label = 'SVVM 3D Studio'
        bl_space_type = 'VIEW_3D'
        bl_region_type = 'UI'
        bl_category = 'SVVM'
        def draw(self, context):
            self.layout.prop(context.scene, 'svvm_animation')
            self.layout.operator('svvm.publish')

    bpy.types.Scene.svvm_animation = bpy.props.BoolProperty(name='アニメーション全体')
    bpy.utils.register_class(SVVM_OT_publish)
    bpy.utils.register_class(SVVM_PT_studio)
    bpy.context.preferences.view.show_splash = False
    for area in bpy.context.window_manager.windows[0].screen.areas:
        if area.type == 'VIEW_3D':
            area.spaces.active.show_region_ui = True
            area.spaces.active.region_3d.view_perspective = 'CAMERA'


def render(data):
    if data['command'] == 'drawing':
        ids = data['selected_clips']
        if not 1 <= len(ids) <= 100:
            raise ValueError('映像アイテムを1〜100件選択してください。')
        return dict(steps=[dict(name='svvm_set_clip_3d', arguments=dict(clip_id=i, **data['parameters']))
                           for i in ids])
    out = Path(data['output_dir']).resolve()
    root = out.parent
    job = build_job(data, root)
    hide = data['parameters'].get('hide', False)
    if hide and len(data['selected_clips']) > 98:
        raise ValueError('元アイテムを非表示にする場合は98件までです。')
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        folder = Path(tmp)
        (folder / 'job.json').write_text(json.dumps(job), encoding='utf-8')
        args = [os.environ.get('SVVM_BLENDER', 'blender'), '--disable-autoexec', '--factory-startup']
        if not job['ui']:
            args.append('--background')
        args += ['--python-exit-code', '1', '--python', str(Path(__file__).resolve()), '--', str(folder)]
        with tempfile.TemporaryFile() as log:
            result = subprocess.run(args, cwd=root, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
            if result.returncode:
                log.seek(max(0, log.tell() - 4096))
                raise ValueError(f'Blender ({result.returncode}): {log.read().decode(errors="replace")}')
        if not (folder / 'count').exists():
            if job['ui']:
                return None
            raise ValueError('Blender がレンダリング結果を返しませんでした。')
        count = int((folder / 'count').read_text())
        steps = []
        for i, prefix in enumerate(('', 'z') if job['depth_map'] else ('',)):
            media = out / (('depth' if i else 'studio') + ('.png' if count == 1 else '.mov'))
            if count == 1:
                (folder / f'{prefix}000000.png').rename(media)
            else:
                subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-framerate', '%d/%d' % tuple(job['fps']),
                                '-i', str(folder / f'{prefix}%06d.png'), '-frames:v', str(count), '-c:v', 'qtrle',
                                '-pix_fmt', 'argb', '-n', str(media)], check=True)
            args = dict(source=str(media.relative_to(root) if job['ui'] else media),
                        media_kind='image' if count == 1 else 'video', track_id=data['next_track_id']+i,
                        frame=data['frame'], duration=count if count > 1 else job['duration'])
            steps.append(dict(name='svvm_add_track', arguments={'name': '3D 深度' if i else '3D Studio'}))
            steps.append(dict(name='svvm_add_media', arguments=args))
            if i:
                last_id = max((c['id'] for t in data['timeline']['tracks'] for c in t['clips']), default=0)
                steps.append(dict(name='svvm_set_hidden', arguments=dict(clip_id=last_id+2, hidden=True)))
    if hide:
        steps.extend(dict(name='svvm_set_hidden', arguments=dict(clip_id=i, hidden=True))
                     for i in data['selected_clips'])
    return dict(steps=steps, message=f"編集用シーン: {out / 'scene.blend'}")


def frontend(project):
    def rpc(method, **params):
        request = dict(jsonrpc='2.0', method=method, params=params)
        if not method.startswith('notifications/'):
            request['id'] = 1
        print(json.dumps(request), flush=True)
        if 'id' in request:
            reply = json.loads(input())
            if 'error' in reply:
                raise ValueError(reply['error']['message'])
            result = reply['result']
            if result.get('isError'):
                raise ValueError(result['content'][0]['text'])
    rpc('initialize', protocolVersion='2025-06-18', capabilities={}, clientInfo=dict(name='studio3d', version='1'))
    rpc('notifications/initialized')
    rpc('tools/call', name='svvm_inspect', arguments=dict(project=project))
    timeline = json.loads(Path(project).read_text(encoding='utf-8'))
    index = timeline.get('selected_timeline_index', 0)
    if index:
        timeline = timeline['additional_scenes'][index - 1]
    out = Path(tempfile.mkdtemp(prefix='studio-', dir=Path.cwd()))
    try:
        result = render(dict(command='edit', output_dir=out, timeline=timeline,
                             frame=timeline.get('current_frame', 0),
                             next_track_id=max((t['id'] for t in timeline['tracks']), default=0) + 1,
                             parameters=dict(source=os.environ.get('SVVM_3D_SCENE'), duration=90)))
        if result:
            for step in result['steps']:
                step['arguments']['scene'] = index
            output = out.name + '.svvm.json'
            rpc('tools/call', name='svvm_batch', arguments=dict(project=project, output=output, steps=result['steps']))
            print(f'保存しました: {output}', file=sys.stderr)
    finally:
        if not any(out.iterdir()):
            out.rmdir()


if __name__ == '__main__':
    try:
        if 'bpy' in sys.modules:
            blender_main(Path(sys.argv[sys.argv.index('--') + 1]))
        elif len(sys.argv) == 2:
            frontend(sys.argv[1])
        else:
            print(json.dumps(render(json.load(sys.stdin))))
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(str(exc))
