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
    (folder / 'job.json').write_text(json.dumps(job))
    studio['blender_main'](folder)
    scene = bpy.context.scene
    assert abs(scene.render.fps / scene.render.fps_base - 30000 / 1001) < 0.001
    image = bpy.data.images.load(str(folder / '000000.png'))
    center = 4 * (24 * 64 + 32)
    assert image.pixels[3] == 0 and image.pixels[center] > image.pixels[center + 2]
    assert (folder.parent / 'scene.blend').is_file()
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
