"""Iyahon project data only. No CLR type resolution or script execution.

Studio 3D includes algorithms adapted from
https://github.com/panko200/Iyahon_D3D11Renderer_Core

MIT License

Copyright (c) 2026 panko200

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""
from bisect import bisect_right
import math
from pathlib import Path


class _IyFrame(int):
    def __new__(cls, value, source, fps):
        frame = int.__new__(cls, value)
        frame.length = source['Length']
        frame.markers = (source.get('KeyFrames') or {}).get('Frames', [])
        frame.fps = fps
        return frame


def iy_color(value):
    if isinstance(value, int):
        value = f'{value & 0xffffffff:08x}'
    if isinstance(value, dict):
        value = ''.join(f'{value.get(k, 255):02x}' for k in 'ARGB')
    s = value.removeprefix('#')
    if len(s) not in (6, 8) or any(x not in '0123456789ABCDEFabcdef' for x in s):
        raise ValueError(f'色指定が不正です: {s}')
    return '#' + (s[2:] + s[:2] if len(s) == 8 else s + 'ff').lower()


def iy_value(obj, key, default, frame):
    raw = obj.get(key)
    if raw is None:
        return default
    if not isinstance(raw, dict) or 'Values' not in raw:
        return raw
    values = raw['Values']
    if not values:
        raise ValueError(f'{key}: Values が空です。')
    mode = raw.get('AnimationType', 0)
    a = values[0]['Value']
    if mode in (0, 'なし') or len(values) == 1:
        return a
    if mode in (5, '移動量指定'):
        return a + frame * values[1]['Value']
    ticks = [0, *getattr(frame, 'markers', ()), getattr(frame, 'length', 1)]
    if all('Frame' in v for v in values):
        ticks = [v['Frame'] for v in values]
    if len(ticks) != len(values) or any(b <= a for a, b in zip(ticks, ticks[1:])):
        raise ValueError(f'{key}: 中間点と値の数または順序が不正です。')
    if frame >= ticks[-1]:
        return values[-1]['Value']
    i = max(0, bisect_right(ticks, frame) - 1)
    a, b = values[i]['Value'], values[i+1]['Value']
    t = max(0, frame-ticks[i]) / (ticks[i+1]-ticks[i])
    if mode in (3, '瞬間移動'):
        return a
    if mode in (103, '加減速移動', 10403, 'Sine_InOut'):
        t = (1-math.cos(math.pi*t))/2
    elif mode in ('Sine_In', 10401):
        t = 1-math.cos(math.pi*t/2)
    elif mode in ('Sine_Out', 10402):
        t = math.sin(math.pi*t/2)
    elif mode in ('Linear_Bezier',100000):
        t = _iy_bezier(raw['Bezier'],t)
    elif isinstance(mode,int) and 10001 <= mode <= 10404 and mode%100 in range(1,5):
        t = _iy_ease(t,(3,4,5,6,2)[(mode-10000)//100],mode%100)
    elif mode not in (1, '直線移動'):
        raise ValueError(f'{key}: 3D変換で未対応の移動方式です: {mode}')
    return a + (b-a)*t


def _iy_type(value):
    return value.get('$type', '').split(',')[0].rsplit('.', 1)[-1]


def _iy_transform(source, frame):
    def n(key):
        return iy_value(source, key, 0, frame)
    return dict(location=[n('X')/100, -n('Y')/100, n('Z')/100],
                rotation=[n('RotationX'), -n('RotationY'), -n('Rotation')])


def _iy_native(timeline, selected):
    items = []
    for track in timeline['tracks']:
        if not track.get('visible', True):
            continue
        for clip in track['clips']:
            if clip.get('hidden'):
                continue
            if clip.get('voice') or clip['kind'] == 'audio':
                if not track.get('muted'):
                    voice = clip.get('voice') or {}
                    items.append({'$type':'VoiceItem' if voice else 'AudioItem',
                                  'Frame':clip['start_frame'], 'Length':clip['duration_frames'],
                                  'CharacterName':voice.get('character',''), 'FilePath':clip.get('source'),
                                  'Hatsuon':voice.get('spoken_text'), 'Serif':voice.get('text')})
                continue
            if selected and clip['id'] not in selected:
                continue
            metadata = clip.get('ymmp_opaque') or {}
            if not (selected or metadata or clip.get('depth_test')):
                continue
            shape = metadata.get('shape') or {}
            item = {'Frame':clip['start_frame'], 'Length':clip['duration_frames'], 'Layer':track.get('id',0),
                    'ShapeType2':shape.get('shape_type2', ''), 'ShapeParameter':shape.get('shape_parameter'),
                    'VideoEffects':[e['value'] for e in metadata.get('effects', [])],
                    '_disableD3D11Lighting':clip.get('unlit', False),
                    '_useD3D11DepthSort':clip.get('depth_test',False) or bool(selected)}
            item['KeyFrames'] = dict(Frames=[tick-item['Frame'] for tick in clip.get('shared_keyframes',[])])
            if not shape:
                kind = {'image':'ImageItem','video':'VideoItem','text':'TextItem'}.get(clip['kind'])
                if kind is None:
                    raise ValueError(f"3D変換の対象外です: {clip['name']}")
                style = clip.get('text_style') or {}
                item.update(Text=clip['name'], FilePath=clip.get('source'), FontSize=style.get('font_size',48),
                            FontColor=(style.get('fill_alpha',255)<<24) | (style.get('fill',0xffffff)&0xffffff))
                item['$type'] = kind
            for key, field, default in [('Zoom','scale',100), ('X','position_x',0), ('Y','position_y',0),
                                        ('Z','z',(clip.get('depth') or {}).get('z',0)), ('Rotation','rotation',0),
                                        ('Opacity','opacity',100)]:
                keys = clip.get(field+'_keyframes')
                item[key] = clip.get(field,default)
                if keys:
                    item[key] = dict(AnimationType=1, Values=[dict(Frame=k['frame']-item['Frame'],Value=k['value']) for k in keys])
            items.append(item)
    return dict(Items=items)


def iy_scene(timeline, job, start, root):
    width = max(job['width'], job['height'])
    spec = dict(items=[], render=dict(engine='cycles', samples=4),
                camera=dict(location=[0,0,10], rotation=[0,0,0], lens=36000/width))
    hidden = {s['Layer'] for s in (timeline.get('LayerSettings') or {}).get('Items',[]) if s.get('IsHidden')}
    fps = (timeline.get('VideoInfo') or {}).get('FPS') or job['fps'][0]/job['fps'][1]
    end = start + (job['duration'] if job['animate'] or job['ui'] else 1)
    for index, src in enumerate(timeline['Items']):
        if src.get('IsHidden') or src.get('Layer') in hidden:
            continue
        at = src.get('Frame',0)
        first, last = max(at,start), min(end,at+src.get('Length',0))
        if first >= last:
            continue
        if _iy_type(src) in ('VoiceItem','AudioItem'):
            if src.get('IsMuted'):
                continue
            reading = src.get('Hatsuon') or ''
            audio = src.get('FilePath') or ''
            if reading.lower().endswith('.wav'):
                audio, reading = reading, ''
            cue = dict(start=at-start,duration=src['Length'],character=src.get('CharacterName') or '',
                       reading=reading or src.get('Serif') or '')
            if audio.lower().endswith('.wav'):
                path = root / audio.replace('\\\\','/')
                if path.is_file():
                    cue['wav'] = str(path)
            spec.setdefault('speech',[]).append(cue)
            continue
        layer = str(src.get('Layer',0))
        if _iy_type(src) in ('VideoItem','ImageItem') and src.get('FilePath'):
            job.setdefault('images',{})[layer] = str(root / src['FilePath'].replace('\\','/'))
        shape = src.get('ShapeParameter') or {}
        kind = _iy_type(shape) or (src.get('ShapeType2') or '').split(',')[0].rsplit('.',1)[-1].replace('Plugin','Parameter')
        frame = _IyFrame(first-at, src, fps)
        transform = _iy_transform(src,frame)
        if kind in ('D3DEnvironmentShapeParameter','D3DLightShapeParameter'):
            iy_world(spec,shape,frame,transform,root)
            continue
        effects = []
        for field in ('BeforeVideoEffects','VideoEffects','AfterVideoEffects'):
            for effect in src.get(field) or []:
                if not effect.get('IsEnabled', True) or not effect.get('$type','').startswith('Iyahon_D3D11Renderer_Core.'):
                    continue
                if _iy_type(effect) in ('D3DCameraPathVideoEffect','D3DAtmosphereVideoEffect','D3DDepthOfFieldVideoEffect'):
                    if _iy_type(effect) == 'D3DCameraPathVideoEffect':
                        effect = _iy_path(effect,frame,start-at,end-start)
                    iy_world(spec,effect,frame,transform,root)
                    if _iy_type(effect) == 'D3DCameraPathVideoEffect':
                        # Iyahon specifies vertical FOV; Blender auto-fits the longer dimension.
                        camera = spec['camera']
                        for key in [camera, *camera.get('path',[])]:
                            key['lens'] *= job['height']/width
                else:
                    effects.append(effect)
        name = f'YMM {index+1}'
        if kind in ('D3DModelShapeParameter','D3DPrimitiveShapeParameter'):
            item = iy_model(shape,frame,root)
            if 'embedded_mesh' in item:
                item['embedded_mesh']['root'] = str(root)
            if any(shape.get(k) for k in ('CustomRigData','CustomShapeKeysData','VmdFilePath','BonePoseTimelineData','EnableSpringBone','EnableAutoBlink','LipSyncMode','ShapeKeys','BoneTracks')):
                job.setdefault('rigs',{})[name] = [shape,start-at,str(root),src['Length'],frame.markers]
        elif not src.get('_useD3D11DepthSort'):
            continue
        elif _iy_type(src) == 'TextItem':
            item = dict(type='text',text=src.get('Text',''),scale=iy_value(src,'FontSize',34,frame)/100,
                        color=iy_color(src.get('FontColor') or '#FFFFFFFF'))
        elif _iy_type(src) in ('ImageItem','VideoItem'):
            image = (root / src['FilePath'].replace('\\','/')).resolve(strict=True)
            item = dict(type='plane',image=str(image),color='#ffffffff')
            job.setdefault('fit',{})[name] = True
        else:
            continue
        item['name'] = name
        job.setdefault('layers',{})[layer] = name
        if src.get('_disableD3D11Lighting'):
            item['unlit'] = True
        for key, delta in transform.items():
            item[key] = [v+d for v,d in zip(item.get(key,[0,0,0]),delta)]
        base = item.get('scale',1)
        base = base if isinstance(base,(tuple,list)) else [base]*3
        item['scale'] = [s*iy_value(src,'Zoom',100,frame)/100 for s in base]
        alpha = iy_value(src,'Opacity',100,frame)/100
        if alpha < 1 and isinstance(item.get('color'),str):
            color = item['color'].lstrip('#')
            item['color'] = '#' + color[:6] + f'{round(int(color[6:] or "ff",16)*alpha):02x}'
        if first > start or last < end:
            job.setdefault('visibility',{})[name] = [first-start,last-start]
        if last-first > 1 and any(isinstance(src.get(k),dict) and len(src[k].get('Values',[]))>1
                                 for k in ('X','Y','Z','Rotation','RotationX','RotationY','Zoom')):
            keys = []
            for tick in range(first,last):
                local = _IyFrame(tick-at,src,fps)
                k = _iy_transform(src,local)
                for field in transform:
                    k[field] = [v+a-b for v,a,b in zip(k[field],item[field],transform[field])]
                k.update(frame=tick-start,scale=[s*iy_value(src,'Zoom',100,local)/100 for s in base])
                keys.append(k)
            item['keyframes'] = keys
        for effect in effects:
            if not iy_effect(spec,item,effect,frame,root):
                raise ValueError(f"未対応の3Dエフェクトです: {_iy_type(effect)}")
        spec['items'].append(item)
    if not spec['items']:
        raise ValueError('指定範囲に表示対象の3Dアイテムがありません。')
    if 'wind' in spec:
        for entry in spec.get('effects',[]):
            if entry['type'] == 'iy_particles' and entry.get('affect_by_scene_wind'):
                entry['gravity'] = [a+180*b for a,b in zip(entry['gravity'],spec['wind'])]
        for cfg in job.get('rigs',{}).values():
            cfg[0]['scene_wind'] = spec['wind']
    if any(cfg[0].get('LipSyncMode') for cfg in job.get('rigs',{}).values()):
        for cue in spec.get('speech',[]):
            if 'wav' in cue:
                cue['levels'] = _studio_rig_wav_envelope(cue['wav'],fps)
    return spec
