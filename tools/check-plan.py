#!/usr/bin/env python3
"""Chapter 5 Linux acceptance demo. Requires built svvm, FFmpeg, ImageMagick 7 and Rust tests."""
import argparse
import array
import json
import math
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import wave

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO))
sys.dont_write_bytecode = True
from bench_export import clip, png, project, track, write_project

# The CLI cannot drive editor history, internal jobs or preview drags. Check the
# actual Rust harness output too: cargo test exits successfully on zero matches.
TESTS = [
    ['reload_requires_two_identical_stamps_and_ignores_missing_or_accepted_files',
     'invalidation_rejects_old_job_and_allows_worker_restart'],
    ['ripple_retake_preserves_gaps_keys_and_history_without_splitting_groups',
     'mixed_conflict_choices_and_automatic_changes_undo_together',
     'script_keeps_identical_captions_distinct_and_in_time_order',
     'spreadsheet_preserves_multiline_cells_and_rejects_extra_columns',
     'editor_query_keeps_speed_and_mora_timings',
     'aisp_saved_pronunciation_survives_engine_mapping_and_retuning',
     'cloud_merge_uses_the_seen_remote_and_rejects_duplicate_ids',
     'loopback_webdav_conditional_create_update_and_race'],
    ['hidden_folder_masks_descendant_without_changing_id',
     'continuous_portrait_uses_only_overlapping_mouth_frames_and_keeps_expression_priority',
     'idle_breathing_and_gaze_preserve_existing_keys_and_use_speaker_intervals'],
    ['reduction_preserves_turns_and_recording_emits_editable_keys',
     'camera_seek_is_deterministic_and_respects_target_layers_and_captions',
     'motion_edit_tracks_phase_and_restores_endpoint_on_undo',
     'bezier_and_random_keyframe_sampling_is_stable_across_save_and_seek'],
    ['cut_keeps_bgm_fixed_and_undo_restores_sources',
     'ripple_after_mute_moves_aligned_segments_only_and_undo_restores_both_edits'],
    ['accepts_existing_v1_manifest_and_rejects_unknown_platforms',
     'validates_sdk_v2_declarations_and_permissions',
     'registration_binds_permissions_layout_and_path_free_slots',
     'sdk_v2_mcp_requires_per_command_exposure',
     'disabled_effects_preserve_unknown_parameters_but_reject_invalid_references',
     'material_ids_reject_missing_clips_and_indirect_cycles',
     'replacement_of_secondary_material_invalidates_preview',
     'mixes_still_and_video_slots_across_ordered_passes_and_seeks',
     'generated_title_and_keys_are_single_reversible_edits',
     'authenticated_obs_v5_loopback_lists_and_triggers_exact_name',
     'obs_assignments_roundtrip_and_never_shadow_commands'],
]
LIMITS = [
    'Same-build native JSON round trip and fixed pixel probes; not a historical binary or GUI file watcher.',
    'Generated recorded tones, not live synthesis. Retake, conflict handling and Undo use Rust tests; no remote engine or three-line engine reimport.',
    'Small RGB PSD and PNG; folder visibility and acting evaluated in Rust, not Photoshop or a live AI model.',
    'CPU export and frame seeks; curve edits and drag reduction tested below the GUI, not pointer events or real-time playback.',
    'Synthetic PCM MKV and chapter metadata, not OBS hotkeys, live recording or transcription inference.',
    'Basic Shift-JIS EXO and SDK validation on Linux only. No macOS/Metal, Windows host or cross-OS comparison.',
]


def check(ok, detail):
    if not ok:
        raise AssertionError(detail)


def load(path):
    return json.loads(path.read_text(encoding='utf-8'))


def items(path):
    return [c for t in load(path)['tracks'] for c in t['clips']]


def tone(path, hz, frames, delay=0):
    # Integral cycles, exact 30 fps boundaries; independent frequencies expose duplicate mixing.
    with wave.open(str(path), 'wb') as out:
        out.setparams((1, 2, 48000, 0, 'NONE', 'not compressed'))
        period = b''.join(struct.pack('<h', round(4500 * math.sin(math.tau * hz * i / 48000)))
                          for i in range(1600))
        out.writeframes(bytes(delay * 3200) + period * (frames - delay))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('binary', nargs='?', type=Path, default=os.getenv('SVVM', REPO / 'target/debug/svvm'))
    p.add_argument('--out', type=Path, help='new directory to create (default: persistent temporary directory)')
    p.add_argument('--test-bin', type=Path, action='append', help='repeat for svvm and svvm_core test executables instead of cargo test --offline')
    args = p.parse_args()
    if not sys.platform.startswith('linux'):
        p.error('this suite targets Linux')
    for tool in ['ffmpeg', 'ffprobe', 'magick'] + ([] if args.test_bin else ['cargo']):
        if not shutil.which(tool):
            p.error(f'{tool} required on PATH')
    binary = args.binary.resolve(strict=True)
    root = args.out.resolve() if args.out else Path(tempfile.mkdtemp(prefix='svvm-plan-'))
    if args.out:
        root.mkdir(parents=True)
    print('Artifacts:', root, flush=True)
    env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'), XDG_DATA_HOME=str(root / 'data'),
               XDG_CACHE_HOME=str(root / 'cache'))
    report = {'platform': sys.platform, 'binary': str(binary), 'limits': LIMITS, 'passed': []}

    def run(*cmd, reject=None):
        proc = subprocess.run(list(map(str, cmd)), cwd=root, env=env, capture_output=True, timeout=90)
        errors = proc.stderr.decode(errors='replace')
        if reject:
            check(proc.returncode > 0 and reject in errors, f'expected refusal mentioning {reject}: {cmd}: {errors}')
        else:
            check(proc.returncode == 0, f'{cmd}: {proc.returncode}: {errors}')
        return proc.stdout

    def sv(*args, **kwargs):
        return run(binary, *args, **kwargs)

    def ff(*args):
        return run('ffmpeg', '-nostdin', '-v', 'error', *args)

    def rgb(path):
        return ff('-i', path, '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')

    def audio(path):
        data = array.array('h', ff('-i', path, '-ac', 1, '-ar', 48000, '-f', 's16le', '-'))
        if sys.byteorder == 'big':
            data.byteswap()
        return data

    def save(name, value):
        return write_project(root, name, value)

    def passed(stage, description):
        report['passed'].append(dict(stage=stage, checks=description, rust=TESTS[stage]))
        save('report', report)
        print(f'{stage}: PASS {description}\n   Limit: {LIMITS[stage]}', flush=True)

    names = sum(TESTS, [])
    commands = ([[binary.resolve(strict=True)] for binary in args.test_bin] if args.test_bin else
                [['cargo', 'test', '--locked', '--offline', '--workspace', '--']])
    log = root / 'rust-tests.log'
    with log.open('w') as output:
        for command in commands:
            tests = subprocess.run([*command, '--color', 'never', '--format', 'pretty', '--test-threads=1', *names],
                                   cwd=REPO, env=env, stdout=output, stderr=subprocess.STDOUT)
            check(tests.returncode == 0, f'focused Rust tests failed: {log}')
    ran = re.findall(r'^test (?:\S+::)?(\w+) \.\.\. ok$', log.read_text(), re.M)
    check(sorted(ran) == sorted(names), f'missing, ignored or ambiguous Rust tests: {set(names) ^ set(ran)}; see {log}')

    # 0: native v1 project. Compare decoded samples, not PNG/container bytes.
    bg = root / 'field.png'
    png(bg, 160, 96)
    beep = root / 'cue.wav'
    tone(beep, 600, 6)
    mask = dict(kind='rectangle', width=24, height=24, round=0, color_argb=0xffffffff)
    native = save('baseline', project([
        track(1, 'video', [clip(1, 0, 30, 'image', str(bg))], 'field'),
        track(2, 'video', [clip(2, 6, 6, 'image', layer_item=dict(type='effect', mask=mask, invert=False, blur=0),
                                effects=[dict(kind='invert')])], 'invert center'),
        track(3, 'text', [clip(3, 15, 12, 'text', name='Hi')], 'caption'),
        track(4, 'audio', [clip(4, 9, 6, 'audio', str(beep))], 'cue')], 160, 96))
    saved = root / 'saved.json'
    sv('--set-scene-background', native, saved, 0, '#FF000000')
    metrics = json.loads(sv('--bench-preview', native, 2))
    check(metrics['svvm_peak_rss_kib'] > 0 and metrics['load_ms'] >= 0 and metrics['seek_median_ms'] >= 0, metrics)
    report['baseline'] = metrics
    images = []
    mixes = []
    for path in (native, saved):
        frames = []
        for n in (0, 8, 18):
            still = root / f'{path.stem}-{n}.png'
            sv('--save-frame', path, still, 0, n)
            frames.append(rgb(still))
        images.append(frames)
        mix = path.with_suffix('.wav')
        sv('--export-wav', path, mix)
        mixes.append(audio(mix))
    plain, partial, caption = images[0]
    center = 3 * (48 * 160 + 80)
    check(images[0] == images[1] and len(plain) == 160 * 96 * 3, 'frame round trip')
    # The composite passes through FFmpeg's YUV conversion, unlike the source still.
    check(all(abs(a-b) <= 5 for a, b in zip(plain[:480], partial[:480])) and all(abs(a+b-255) <= 5 for a, b in
          zip(plain[center:center+3], partial[center:center+3])), 'partial filter extent or inversion')
    check(sum(a != b for a, b in zip(plain, caption)) > 100, 'missing caption')
    samples = mixes[0]
    check(samples == mixes[1] and len(samples) == 48000 and not any(samples[:14400]) and
          max(samples[14400:16000]) > 1000 and not any(samples[24000:]), 'cue moved or lost')
    passed(0, 'native round trip, caption, masked composite, PCM, load/seek/RSS')

    # 1: produce an editable paired project without contacting a speech engine.
    base = project([track(1, 'video', [clip(1, 0, 900, 'image', str(bg))], 'field')], 160, 96)
    base['voice_characters'] = {name: dict(style=i, tuning=dict(additional_time=0))
                                for i, name in enumerate(('Ada', 'Ben'))}
    current = save('dialogue-start', base)
    for i in range(10):
        speaker = ('Ada', 'Ben')[i % 2]
        sound = root / f'line-{i}.wav'
        tone(sound, 330 if i % 2 else 510, 90)
        sound.with_suffix('.txt').write_text(f'{speaker} {i+1}', encoding='utf-8')
        dest = root / f'dialogue-{i+1}.json'
        sv('--add-recorded-voice', current, dest, i*90, speaker, sound)
        current = dest
    voices = sorted((c for c in items(current) if c.get('voice')), key=lambda c: c['start_frame'])
    check(len(voices) == 10 and len({c['group_id'] for c in voices}) == 10, 'lost dialogue identities')
    captions = {c['group_id']: c for c in items(current) if c['kind'] == 'text'}
    for i, voice in enumerate(voices):
        cap = captions[voice['group_id']]
        check(voice['voice']['character'] == ('Ada', 'Ben')[i%2] and cap['name'] == voice['voice']['text']
              and cap['start_frame'] == voice['start_frame'] == 90*i
              and cap['duration_frames'] == voice['duration_frames'] == 90, f'line {i+1} lost sync')
    dialogue_mix = root / 'dialogue.wav'
    sv('--export-wav', current, dialogue_mix)
    dialogue = audio(dialogue_mix)
    check(len(dialogue) == 30 * 48000, 'ten-line duration')
    for i in range(10):
        start = i * 3 * 48000
        segment = dialogue[start:start+48000]
        rises = sum(a <= 0 < b for a, b in zip(segment, segment[1:]))
        check(abs(rises - (330 if i % 2 else 510)) <= 1, f'wrong voice at line {i+1}: {rises} Hz')
    passed(1, 'two speakers, ten recorded lines; Rust 90→120 anchors, ripple, save/reload, conflict and Undo')

    # 2: named PSD layers from our own images. Pin the mouth while changing the face.
    mouth = root / 'mouth.png'
    png(mouth, 160, 96, seed=2, alpha=True)
    psd = root / 'actor.psd'
    run('magick', bg, '(', bg, '-set', 'label', 'Face', ')', '(', mouth, '-set', 'label', 'Mouth', ')',
        '-colorspace', 'sRGB', '-depth', 8, psd)
    actor = root / 'actor.json'
    sv('--import-psd', psd, actor)
    data = load(actor)
    layers = {t['name']: t for t in data['tracks']}
    check(set(layers) == {'Face', 'Mouth'} and all(t['visible'] for t in layers.values()), layers.keys())
    for name, original in [('Face', bg), ('Mouth', mouth)]:
        decoded = rgb(Path(layers[name]['clips'][0]['source']))
        check(decoded == rgb(original), f'{name} extraction changed RGB')
    lib = root / 'expressions.json'
    sv('--save-psd-expression', actor, lib, 'smile')
    sv('--fix-psd-layer', lib, 'Mouth', 'on')
    for t in layers.values():
        t['visible'] = False
    data['tracks'].append(track(99, 'video', [clip(99, 0, 150, 'image', str(mouth))], 'PNG'))
    mixed = save('mixed', data)
    applied = root / 'smile.json'
    sv('--apply-psd-expression', mixed, lib, 'smile', applied)
    check({t['name']: t['visible'] for t in load(applied)['tracks']} == {'Face': True, 'Mouth': False, 'PNG': True},
          'manual mouth or PNG changed')
    replacement = root / 'replacement.psd'
    run('magick', bg, '(', bg, '-set', 'label', 'Face', ')', '-depth', 8, replacement)
    before = applied.read_bytes()
    sv('--update-psd', applied, replacement, 'missing.json', reject='Mouth')
    check(not (root / 'missing.json').exists() and applied.read_bytes() == before, 'failed PSD refresh committed')
    sv('--spine-fixture', 'spine')
    flag = root / 'flag.mov'
    sv('--spine-render', 'spine/flag.json', 'spine/flag.atlas', 'wave', flag, 'default')
    rgba = ff('-i', flag, '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
    info = json.loads(run('ffprobe', '-v', 'error', '-show_streams', '-of', 'json', flag))['streams'][0]
    stride = info['width'] * info['height'] * 4
    check(len(rgba) == stride*30 and rgba[:stride] != rgba[15*stride:16*stride], 'Spine pose or duration')
    check({0, 192, 255} <= set(rgba[3:stride:4]), 'Spine lost transparent or semitransparent pixels')
    passed(2, 'PSD layer pixels, PNG, expression lock, missing part, rollback and animated Spine alpha')

    # 3: ten-second title at six fps. Compare true sequential MP4 decode against random seeks.
    title = project([track(1, 'video', [clip(1, 0, 60, 'image', str(bg))], 'pan'),
                     track(2, 'text', [clip(2, 0, 60, 'text', name='GO', scale=70)], 'fixed')], 160, 96)
    title.update(frame_rate_num=6, camera=dict(target_layer_start=0, target_layer_end=0,
        exclude_fixed_captions=True, keyframes=[dict(frame=0, position=[0, 0, 0]), dict(frame=59, position=[36, 0, 0])]))
    bounce = root / 'letters.json'
    sv('--letter-motion', save('title-source', title), bounce, 2, save('bounce', dict(preset='bounce', stagger_frames=3,
        duration_frames=6, scale_percent=20)))
    check(any(c['id'] == 2 and c.get('hidden') for c in items(bounce)), 'original title was not preserved')
    letters = sorted((c for c in items(bounce) if c['kind'] == 'text' and not c.get('hidden')), key=lambda c: c['start_frame'])
    check([(c['name'], c['start_frame']) for c in letters] == [('G', 0), ('O', 3)] and
          all(len(c['scale_keyframes']) == 3 for c in letters), 'letter bounce keys')
    motion = root / 'title.json'
    sv('--set-keyframe-mode', bounce, motion, letters[0]['id'], 'scale', 0, 'bezier:0.25,0,0.75,1')
    changed = next(c for c in items(motion) if c['id'] == letters[0]['id'])
    check(changed['scale_keyframes'][0] != letters[0]['scale_keyframes'][0]
          and changed['scale_keyframes'][1:] == letters[0]['scale_keyframes'][1:], 'curve edit lost midpoint')
    movie = root / 'demo.mp4'
    sv('--export-mp4', motion, movie, '--encoder', 'cpu')
    video = rgb(movie)
    size = 160*96*3
    check(len(video) == 60*size, 'title duration')
    seeks = []
    for n in (48, 14, 31, 2):
        still = root / f'seek-{n}.png'
        sv('--save-frame', motion, still, 0, n)
        sought = rgb(still)
        error = sum(abs(a-b) for a, b in zip(sought, video[n*size:(n+1)*size])) / size
        check(len(sought) == size and error < 10, f'frame {n} seek vs H.264 RGB MAE {error}')
        seeks.append(sought)
    check(sum(a != b for a, b in zip(*seeks[:2])) > size//3, 'camera did not move')
    white = lambda frame: {i for i in range(0, size, 3) if min(frame[i:i+3]) > 245}
    check(len(white(seeks[0]) & white(seeks[1])) > 20, 'caption did not stay fixed')
    passed(3, 'ten-second staggered title, moving camera, fixed caption, H.264 sequential vs seek')

    # 4: three independent non-overlapping attacks and simultaneous steady tones.
    incoming = root / 'incoming'
    incoming.mkdir()
    recording = incoming / 'capture.mkv'
    inputs = []
    for i, hz in enumerate((300, 600, 900)):
        wav = root / f'stem-{i}.wav'
        tone(wav, hz, 30, i*6)
        inputs.extend(['-i', wav])
    chapter = root / 'chapters.txt'
    chapter.write_text(';FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=400\nEND=1000\ntitle=Join\n')
    ff('-f', 'lavfi', '-i', 'color=blue:s=160x96:r=30:d=1', *inputs, '-i', chapter,
       '-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:a', '-map_chapters', 4,
       '-c:v', 'ffv1', '-c:a', 'pcm_s16le', recording)
    obs = root / 'obs.json'
    sv('--import-obs', recording, obs)
    tracks = load(obs)['tracks']
    check(tracks[0]['muted'] and tracks[0]['clips'][0]['kind'] == 'video', 'original audio not muted')
    stems = [c for t in tracks if not t['muted'] for c in t['clips'] if c['kind'] == 'audio']
    check([(c['audio_track_index'], c['start_frame'], c['duration_frames']) for c in stems] ==
          [(1, 0, 30), (2, 0, 30), (3, 0, 30)], 'OBS track mapping')
    check(any(c['name'] == 'Join' and c['start_frame'] == 12 for c in items(obs)), 'chapter timing')
    mix = root / 'obs.wav'
    sv('--export-wav', obs, mix)
    decoded = audio(mix)
    # Compare against the isolated cue gain to catch duplicate playback even if all
    # stems are doubled. Correlation also detects swapped or missing frequencies.
    gain = max(samples)
    check(len(decoded) == 48000, 'OBS duration')
    for frame in (1, 7, 13):
        segment = decoded[frame*1600:(frame+1)*1600]
        for i, hz in enumerate((300, 600, 900)):
            level = sum(s*math.sin(math.tau*hz*n/48000) for n, s in enumerate(segment)) / 800
            expected = gain if frame >= 6*i else 0
            check(abs(level-expected) < gain*.02, f'OBS {hz} Hz frame {frame}: {level} vs {expected}')
    watched = root / 'watched'
    incomplete = incoming / 'unfinished.mkv'
    incomplete.write_bytes(recording.read_bytes()[:24])
    for _ in range(2):
        sv('--watch-input', incoming, watched, 0)
    outputs = list(watched.glob('*.json'))
    check(len(outputs) == 1 and items(outputs[0]) == items(obs), 'incomplete or repeated OBS registration')
    cues = json.loads(sv('--suggest-sfx', obs))['proposals']
    check(any(c['frame'] == 0 and c['kind'] == 'cut' for c in cues), 'missing cut cue')
    once, twice = root / 'once.json', root / 'twice.json'
    sv('--apply-sfx', obs, once, beep, 0)
    sv('--apply-sfx', once, twice, beep, 0)
    check(items(once) == items(twice) and sum(c.get('source') == str(beep) for c in items(twice)) == 1, 'duplicate cue')
    metadata = {str(path): dict(author='Demo', credit=name, url='', work_id=name, confirmed=True)
                for path, name in [(recording, 'Capture'), (beep, 'Bell'), (bg, 'Unused')]}
    credits = root / 'credits.txt'
    sv('--export-credits', twice, save('metadata', metadata), credits)
    text = credits.read_text()
    check('Capture' in text and 'Bell' in text and 'Unused' not in text, 'wrong material credits')
    passed(4, 'OBS three stems, chapter, PCM sync, stable registration, repeat SFX and credits')

    # 5: prepare separate supported and unsupported sources; never strip effects in place.
    sample = ('[exedit]\nwidth=160\nheight=96\nrate=30\nscale=1\n[0]\nstart=5\nend=14\nlayer=1\n'
              '[0.0]\n_name=画像ファイル\nfile=field.png\n[0.1]\n_name=標準描画\nX=-10,20,1\n'
              '[1]\nstart=1\nend=24\nlayer=2\n[1.0]\n_name=テキスト\ntext=' + '字幕'.encode('utf-16le').hex() + '\n')
    unknown = root / 'unknown.exo'
    original = (sample + '[1.1]\n_name=未知効果\n').encode('cp932')
    unknown.write_bytes(original)
    audit = json.loads(sv('--inspect-exo', unknown))
    save('compatibility', audit)
    check(len(audit['unsupported']) == 1 and '未知効果' in audit['unsupported'][0] and
          audit['clips'][1]['text'] == '字幕', audit)
    sv('--import-exo', unknown, 'refused.json', reject='未知効果')
    check(unknown.read_bytes() == original and not (root / 'refused.json').exists(), 'unsafe EXO import')
    source = root / 'supported.exo'
    source.write_bytes(sample.encode('cp932'))
    sv('--import-exo', source, 'converted.json')
    sv('--export-exo', 'converted.json', 'roundtrip.exo')
    result = json.loads(sv('--inspect-exo', 'roundtrip.exo'))
    image = result['clips'][0]
    check(source.read_bytes() == sample.encode('cp932') and not result['unsupported'] and result['clips'] == audit['clips']
          and Path(image['source']) == bg and (image['start_frame'], image['end_frame']) == (4, 14)
          and [(k['frame'], k['value']) for k in image['movement']['x']] == [(4, -10), (13, 20)], result)
    sv('--export-exo2', 'converted.json', 'scene.exo')
    check(json.loads(sv('--inspect-exo', 'scene.exo')) == result, 'AviUtl 2 EXO profile')
    sv('--export-object', 'converted.json', 'scene.object')
    # Aliases store frame numbers but do not carry a scene canvas or frame rate.
    alias = json.loads(sv('--inspect-object', 'scene.object'))
    check(alias['clips'] == result['clips'] and not alias['unsupported'], 'native alias scene')
    sv('--import-object', 'scene.object', 'alias.json')
    sv('--export-exo', 'alias.json', 'from-alias.exo')
    check(json.loads(sv('--inspect-exo', 'from-alias.exo')) == alias, 'alias to classic EXO')
    saved_alias = (root / 'alias.json').read_bytes()
    sv('--import-object', 'scene.object', 'alias.json', reject='未使用')
    check((root / 'alias.json').read_bytes() == saved_alias, 'destination overwritten')
    sv('--export-aup2', 'converted.json', 'native.aup2')
    original = (root / 'native.aup2').read_bytes()
    native = json.loads(sv('--inspect-aup2', 'native.aup2'))
    check(not native['unsupported'] and native['objects'][0]['id'] == 2, native)
    sv('--set-aviutl-text', 'native.aup2', 'patched.aup2', '2', '変更\n字幕')
    check((root / 'native.aup2').read_bytes() == original and
          (root / 'patched.aup2').read_bytes() == original.replace('テキスト=字幕'.encode(), 'テキスト=変更\\n字幕'.encode()), 'lossy AUP2 patch')
    sv('--import-aup2', 'patched.aup2', 'patched.json')
    patched = json.loads((root / 'patched.json').read_bytes())
    check(patched['tracks'][1]['clips'][0]['name'] == '変更\n字幕' and patched['width'] == 160, patched)
    (root / 'motion.anm').write_bytes('--track0:速度,0,100,30\nobj.x=obj.time*obj.track0'.encode('cp932'))
    (root / 'params.json').write_text('{"track0":60}')
    sv('--apply-aviutl-script', 'patched.json', 'baked.json', '1', 'motion.anm', 'params.json', '--trust-script')
    baked = json.loads((root / 'baked.json').read_bytes())['tracks'][0]['clips'][0]
    check(baked['position_x_keyframes'][-1]['frame'] == 13 and baked['position_x_keyframes'][-1]['value'] == 18, baked)
    sv('--plugin-init', 'example', 'org.svvm.chapter-five')
    sv('--plugin-validate', 'example')
    # Only enable the bundled, reviewed sample inside this test's isolated XDG roots.
    plugin = 'org.svvm.studio'
    installed = root / 'data/svvm/plugins' / plugin
    shutil.copytree(REPO / 'plugins/examples' / plugin, installed)
    roles = json.loads(sv('--plugin-validate', installed))['extensions']
    check({c['role'] for c in roles} == {'analyzer', 'panel', 'effect', 'transition'}, roles)
    prefs = root / 'config/svvm/plugins.json'
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(json.dumps({plugin: True}))
    env['SVVM_MCP_PLUGINS'] = '1'
    solid = []
    for color in ('red', 'blue'):
        image = root / f'{color}.png'
        ff('-f', 'lavfi', '-i', f'color={color}:s=64x64', '-frames:v', '1', image)
        solid.append(str(image))
    save('sdk', project([track(1, 'text', [], 'titles'),
                         track(2, 'video', [clip(1, 0, 6, 'image', solid[0]),
                                            clip(2, 6, 6, 'image', solid[1])], 'source'),
                         track(3, 'audio', [clip(3, 0, 6, 'audio', str(beep))], 'sound')], 64, 64))
    commands = [('title', [], {'parameters': {'title': 'hello', 'duration': 8}}),
                ('meter', [3], {}), ('dissolve', [1, 2], {}),
                ('mix', [1], {'non_destructive': True, 'parameters': {'inputs': {'overlay': 2}}})]
    requests = [{'jsonrpc': '2.0', 'id': 0, 'method': 'initialize', 'params': {'protocolVersion': '2025-06-18'}},
                {'jsonrpc': '2.0', 'method': 'notifications/initialized'}]
    for i, (cmd, selected, options) in enumerate(commands, 1):
        args = dict(project='sdk.json', output=f'sdk-{cmd}.json', plugin=plugin, command=cmd,
                    selected_clips=selected, **options)
        requests.append(dict(jsonrpc='2.0', id=i, method='tools/call',
                             params=dict(name='svvm_plugin_command', arguments=args)))
    response = subprocess.run([binary, '--mcp', root], cwd=root, env=env, check=True, timeout=90,
                              input=''.join(json.dumps(r)+'\n' for r in requests), text=True, capture_output=True)
    results = [json.loads(line) for line in response.stdout.splitlines()][1:]
    check(len(results) == 4 and all(r.get('result', {}).get('isError') is False for r in results), results)
    check(any(c['name'] == 'hello' and c['duration_frames'] == 8 for c in items(root/'sdk-title.json')), 'panel output')
    meter = json.loads(results[1]['result']['content'][0]['text'])['message']
    measured = json.loads(meter.split('\n', 1)[1])
    check(measured['samples'] == 3200 and 0 < measured['rms'] < measured['peak'] < 1, measured)
    transition = next(c for c in items(root/'sdk-dissolve.json') if c['kind'] == 'video')
    pixels = rgb(transition['source'])
    check(len(pixels) == 64*64*3*6 and pixels[0] > 240 and pixels[-1] > 240, 'transition endpoints')
    sv('--save-frame', 'sdk-mix.json', 'mix.png', 0, 1)
    r, g, b = rgb(root/'mix.png')[:3]
    check(abs(r-127) < 6 and g < 6 and abs(b-127) < 6, f'live mix: {(r,g,b)}')
    passed(5, 'EXO round trip and refusal, SDK panel, audio meter, transition and saved two-input shader')
    print('Demo:', movie, 'Editable dialogue:', current, 'Report:', root / 'report.json')


if __name__ == '__main__':
    main()
