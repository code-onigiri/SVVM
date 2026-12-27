"""blender -b --factory-startup --python-exit-code 1 -P check.py -- /path/to/org.svvm.studio3d.svvmp"""
import json
from pathlib import Path
import sys
import tempfile
import zipfile

import bpy

with zipfile.ZipFile(sys.argv[-1]) as package:
    studio = {'__name__': 'studio_test'}
    exec(compile(package.read('render.py'), 'render.py', 'exec'), studio)

with tempfile.TemporaryDirectory() as tmp:
    folder = Path(tmp) / 'frames'
    folder.mkdir()
    t = dict(width=64, height=48, frame_rate_num=30000, frame_rate_den=1001,
             tracks=[dict(clips=[dict(id=1, kind='text', name='A', depth={'z': 200}),
                                 dict(id=2, kind='audio', start_frame=3, duration_frames=4,
                                      voice={'character': 'A'})])])
    layer = studio['layer_spec'](t, {1}, dict(unlit=True, tilt=0, extrude=5), 2)
    assert layer['items'][0]['location'][2] == 2
    spec = dict(items=[dict(type='cube', name='front', location=[0, 0, 1], unlit=True, color='#ff0000'),
                       dict(type='sphere', name='back', scale=2, unlit=True, color='#0000ff')],
                render=dict(engine='cycles', samples=1), lip_sync={})
    (folder / 'input.json').write_text(json.dumps(spec))
    job = studio['build_job'](dict(command='scene', timeline=t, parameters=dict(source='input.json', duration=3), frame=4), folder)
    assert job['spec'].pop('speech') == [dict(start=0, duration=3, character='A')]
    del job['spec']['lip_sync']
    job['depth_map'] = True
    (folder / 'job.json').write_text(json.dumps(job))
    studio['blender_main'](folder)
    scene = bpy.context.scene
    assert abs(scene.render.fps / scene.render.fps_base - 30000 / 1001) < 0.001
    image = bpy.data.images.load(str(folder / '000000.png'))
    center = 4 * (24 * 64 + 32)
    assert image.pixels[3] == 0 and image.pixels[center] > image.pixels[center + 2]
    assert (folder.parent / 'scene.blend').is_file()
    depth = bpy.data.images.load(str(folder / 'z000000.png'))
    depth.colorspace_settings.name = 'Non-Color'
    assert depth.pixels[center] < depth.pixels[0] and depth.pixels[0] > .99
    cue = dict(start=-2, duration=12, character='霊夢', reading='あイ。')
    for tick, vowel in [(0,'A'),(4,'I'),(8,None)]:
        weights = studio['_iyr_lip_vowels'](tick,[cue],'霊夢',2,1,30)
        assert weights == ({vowel:1} if vowel else {})
    assert not studio['_iyr_lip_vowels'](0,[cue],'魔理沙',2,1,30)
    frame = studio['_IyFrame'](2,dict(Length=10,KeyFrames=dict(Frames=[4])),30)
    path = dict(Keyframes=[dict(Frame=0,X=0,TangentLengthOut=60),
                           dict(Frame=4,X=120,TangentLengthIn=20)],CurveType=4,TimeSmoothness=0)
    assert studio['_iy_path'](path,frame,2,1)['Keyframes'][0]['X'] == 75
    environment = {'$type':'Iyahon_D3D11Renderer_Core.Lighting.D3DEnvironmentShapeParameter',
                   'OverrideRenderEngine':True, 'RenderEngine':2, 'WorkbenchLighting':2,
                   'EnableSceneWind':True, 'WindDirection':90}
    primitive = {'$type':'Iyahon_D3D11Renderer_Core.Model3D.D3DPrimitiveShapeParameter','ShapeKind':11}
    timeline = dict(Items=[dict(Length=10,ShapeParameter=environment),
                           dict(Length=10,ShapeParameter=primitive,KeyFrames=dict(Frames=[4]),
                                X=dict(AnimationType=1,Values=[dict(Value=x) for x in (0,100,30)]))])
    iy = studio['iy_scene'](timeline,dict(width=160,height=96,fps=[30,1],duration=3,animate=True),2,folder)
    assert iy['items'][0]['keyframes'][2]['location'][0] == 1
    assert abs(iy['wind'][0]-1)<1e-6
    studio['iy_workbench'](scene,iy['workbench'])
    assert scene.display.shading.light == 'FLAT'
    for engine in ['workbench', 'eevee']:
        studio['studio_lighting'](scene, dict(render=dict(engine=engine), environment=dict(ambient_occlusion=True)))
        assert engine.upper() in scene.render.engine
    for kind in ['lattice', 'wind', 'particle_scatter', 'soft_body']:
        studio['studio_effects'](scene, dict(type=kind, target='front'))
    face = scene.objects['back']
    face.shape_key_add(name='Basis')
    mouth = face.shape_key_add(name='Mouth')
    studio['studio_rig'](scene, dict(speech=[dict(start=1, duration=1, character='A')],
                                    lip_sync=dict(object='back', shape_keys=['Mouth'])))
    for frame in [0, 1, 2]:
        scene.frame_set(frame)
        assert (mouth.value > 0) == (frame == 1)
    face.shape_key_add(name='あ')
    studio['iy_rig'](scene,face,dict(LipSyncMode='VoiceItemOnly'),0,folder,[cue])
    scene.frame_set(0)
    assert face.data.shape_keys.key_blocks['あ'].value > .99
