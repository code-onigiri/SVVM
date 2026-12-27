import math


def _iy_audio(scene, cues, targets):
    import numpy as np
    import wave
    from contextlib import ExitStack
    fps = scene.render.fps / scene.render.fps_base
    with ExitStack() as stack:
        sources = [(cue, stack.enter_context(wave.open(cue['wav'],'rb'))) for cue in cues if cue.get('wav')]
        for tick in range(scene.frame_start,scene.frame_end+1):
            mix = np.zeros(1024)
            for cue, wav in sources:
                frame = tick - cue['start']
                if not 0 <= frame < cue['duration']:
                    continue
                rate,width = wav.getframerate(),wav.getsampwidth()
                pos = round(frame*rate/fps)
                if pos >= wav.getnframes():
                    continue
                wav.setpos(pos)
                raw = wav.readframes(min(wav.getnframes()-pos, max(1,round(rate/fps))))
                if width == 3:
                    buf = np.frombuffer(raw, dtype=np.uint8).reshape(-1,3)
                    values = np.pad(buf,((0,0),(1,0))).view('<i4').reshape(-1)/2**31
                elif width == 1:
                    values = np.frombuffer(raw,dtype=np.uint8)/128.-1
                else:
                    values = np.frombuffer(raw,dtype=f'<i{width}') / 2**(8*width-1)
                mono = values.reshape(-1,wav.getnchannels()).mean(axis=1)
                mix += np.interp(np.linspace(0,len(mono)-1,len(mix)),np.arange(len(mono)),mono)
            spectrum = abs(np.fft.rfft(mix*np.hanning(len(mix))))*4/len(mix)
            freq = np.fft.rfftfreq(len(mix),1/(fps*len(mix)))
            def band(lo,hi):
                return float(np.linalg.norm(spectrum[(freq>=lo)&(freq<hi)]))
            metrics = dict(Level=float(np.sqrt(np.mean(mix**2))),Peak=float(abs(mix).max()),
                           Bass=band(20,250),Mid=band(250,4000),Treble=band(4000,20000))
            for node in targets:
                key = node['iy_audio']
                if key == 'Wave':
                    value = mix[round(node['iy_pos']*(len(mix)-1))]
                elif key == 'BandValue':
                    hz = 20*1000**node['iy_pos']
                    value = band(hz*.7,hz*1.4)
                else:
                    value = metrics[key]
                node.outputs[0].default_value = float(value)
                node.outputs[0].keyframe_insert(data_path='default_value',frame=tick)


def iy_bind(scene, job, spec):
    import bpy
    audio = []
    seen = set()
    for obj in scene.objects:
        trees = [m.node_group for m in obj.modifiers if m.type=='NODES']
        trees.extend(slot.material.node_tree for slot in obj.material_slots if slot.material)
        for tree in trees:
            if not tree or tree in seen:
                continue
            seen.add(tree)
            for node in tree.nodes:
                if 'iy_audio' in node and node.outputs[0].is_linked:
                    audio.append(node)
                if 'iy_camera' in node:
                    node.inputs['Object'].default_value = scene.camera
                if 'iy_layer' not in node:
                    continue
                layer = str(node['iy_layer'])
                if node.bl_idname == 'GeometryNodeObjectInfo':
                    other = scene.objects.get(job.get('layers',{}).get(layer,''))
                    if other and other != obj:
                        node.inputs['Object'].default_value = other
                else:
                    source = job.get('images',{}).get(layer)
                    if source:
                        image = bpy.data.images.load(source,check_existing=True)
                        if node.bl_idname == 'GeometryNodeImageTexture':
                            node.inputs['Image'].default_value = image
                        else:
                            node.image = image
    if audio:
        _iy_audio(scene,spec.get('speech',[]),audio)
