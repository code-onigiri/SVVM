"""Exercise the Linux GPUI editor in a private X server, without OBS or WebDAV servers."""

import argparse
import json
import math
import os
from pathlib import Path
import select
import shutil
import subprocess as sp
import tempfile
import time
from contextlib import ExitStack


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('svvm', type=Path)
parser.add_argument('--out', required=True, type=Path)
args = parser.parse_args()
binary = args.svvm.resolve(strict=True)
out = args.out.resolve()
out.mkdir(parents=True, exist_ok=True)
project = out / 'editor-regression.svvm.json'
caption = dict(id=1, name='Editor regression caption', kind='text', start_frame=0, duration_frames=90)
seed = dict(schema_version=1, title='Editor check', width=640, height=360,
            frame_rate_num=30, frame_rate_den=1,
            tracks=[dict(id=1, name='Caption', kind='text', visible=True, muted=False, clips=[caption])])
image = ['magick', 'import'] if shutil.which('magick') else ['import']


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=3)
        except sp.TimeoutExpired:
            process.kill()
            process.wait()


def start(*cmd, **kwargs):
    process = sp.Popen(cmd, env=env, cwd=home, stdout=log, stderr=log, **kwargs)
    stack.callback(stop, process)
    return process


def run(*cmd, optional=False):
    result = sp.run(cmd, env=env, stdout=sp.PIPE, stderr=log, timeout=8, check=not optional)
    return result.stdout if result.returncode == 0 else b''


def x(*args, optional=False):
    return run('xdotool', *map(str, args), optional=optional).decode().strip()


def wait(label, probe):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        for process in (server, wm, app):
            if process and process.poll() is not None:
                raise RuntimeError(f'{process.args[0]} exited ({process.returncode}) while waiting for {label}')
        value = probe()
        if value:
            return value
        time.sleep(0.12)
    raise TimeoutError(label)


def active():
    return x('getactivewindow', optional=True)


def title(w):
    return x('getwindowname', w, optional=True) if w else ''


def capture(w, name):
    run(*image, '-silent', '-window', w, str(out / f'{name}.png'))
    print(name, title(w), flush=True)


def pixels(w, crop):
    return run(*image, '-silent', '-window', w, '-crop', crop, '+repage', '-depth', '8', 'gray:-')


def text(w, crop, minimum=80):
    # Count glyph edges, not merely a non-black frame or a flat panel background.
    width = int(crop.split('x')[0])
    def rendered():
        data = pixels(w, crop)
        edges = sum(i % width != 0 and abs(data[i] - data[i-1]) > 36 for i in range(1, len(data)))
        return data if edges >= minimum else None
    return wait(f'rendered text in {crop} of {title(w)}', rendered)


def click(w, left, top):
    x('mousemove', '--window', w, left, top, 'click', 1)


def launch():
    global app, editor
    app = start(binary, project)
    def editor_window():
        w = active()
        return w if title(w) == 'SVVM' else None
    editor = wait('active SVVM editor', editor_window)
    # The OS title is always SVVM. Check the client-drawn filename past the SVVM prefix.
    return text(editor, title_crop, 120)


def close_editor():
    x('key', 'alt+F4')
    if app.wait(timeout=12):
        raise RuntimeError('editor closed with an error')


def check_unsaved_close():
    original = project.read_bytes()
    x('key', 'Home', 'ctrl+shift+x')
    wait('cut marked project dirty', lambda: pixels(editor, title_crop) != clean)
    close_editor()
    directory = Path(home) / '.local/state/dynamic-aero2-gpui/recoveries'
    snapshot, = directory.glob('*.json')
    assert not any(t['clips'] for t in json.loads(snapshot.read_text())['tracks'])
    assert project.read_bytes() == original, 'closing overwrote the saved project'


def tools(offset):
    # 1px frame, 25px title, 18px menubar; 5 panes + 8 commands and two separators.
    y = 1 + 25 + 18 + 3 + (13 + offset) * 23 + 2 * 5 + 11
    region = f'200x20+242+{y-10}'
    before = pixels(editor, region)
    click(editor, 3 + 74 + 53 + 84 + 31, 35)
    wait('Tools menu painted', lambda: pixels(editor, region) != before)
    text(editor, region)
    click(editor, 300, y)
    def child():
        w = active()
        if w and w != editor:
            geometry = x('getwindowgeometry', '--shell', w, optional=True).splitlines()
            if offset == 3:
                if 'WIDTH=700' in geometry and 'HEIGHT=520' in geometry:
                    return w
            elif title(w) == ('SVVM — プラグインを設定' if offset >= 5 else 'SVVM — 編集') and 'WIDTH=760' in geometry and 'HEIGHT=600' in geometry:
                return w
    return wait(f'Tools dialog at offset {offset}', child)


def dismiss(w, key='Escape'):
    x('key', key)
    wait('dialog closed and editor refocused', lambda: active() == editor and
         not x('getwindowgeometry', w, optional=True))


def save(count):
    previous = project.stat().st_mtime_ns
    x('key', 'ctrl+s')
    wait('project written', lambda: project.stat().st_mtime_ns != previous)
    wait('dirty marker cleared', lambda: pixels(editor, title_crop) == clean)
    data = json.loads(project.read_text())
    clips = [c for track in data['tracks'] for c in track['clips']]
    if data['title'] != seed['title'] or len(clips) != count + 1 or not all(clips[0][k] == v for k, v in caption.items()):
        raise AssertionError(f'Expected original caption and {count} generated clips: {clips}')
    for i, clip in enumerate(clips[1:]):
        angle = i * math.tau / 8
        shape = clip['shape']
        if (clip['duration_frames'] != 150 or shape['kind'] != 'ellipse' or
                shape['width'] != 48 or shape['height'] != 48 or
                math.dist((clip['position_x'], clip.get('position_y', 0)),
                          (120 * math.cos(angle), 120 * math.sin(angle))) > 0.001):
            raise AssertionError(f'Unexpected circle element {i}: {clip}')


with ExitStack() as stack:
    home = stack.enter_context(tempfile.TemporaryDirectory(prefix='svvm-editor-'))
    log = stack.enter_context((out / 'editor.log').open('wb'))
    env = {k: v for k, v in os.environ.items() if k in (
        'PATH', 'LD_LIBRARY_PATH', 'XDG_DATA_DIRS', 'FONTCONFIG_FILE', 'FONTCONFIG_PATH',
        'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'XKB_CONFIG_ROOT', 'LOCALE_ARCHIVE')}
    env.update(HOME=home, XDG_RUNTIME_DIR=home, XDG_SESSION_TYPE='x11', LANG='C.UTF-8',
               DBUS_SESSION_BUS_ADDRESS='disabled:', LIBGL_ALWAYS_SOFTWARE='1')
    plugin = 'org.svvm.studio'
    shutil.copytree(Path(__file__).resolve().parents[1] / 'plugins/examples' / plugin,
                    Path(home) / '.local/share/svvm/plugins' / plugin)
    settings = Path(home) / '.config/svvm/plugins.json'
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps({plugin: True}))
    reader, writer = os.pipe()
    with os.fdopen(reader, 'rb') as display:
        with os.fdopen(writer, 'wb'):
            server = start('Xvfb', '-displayfd', str(writer), '-screen', '0', '1600x1000x24',
                           '-dpi', '96', '-nolisten', 'tcp', '-noreset', pass_fds=(writer,))
        if not select.select([display], [], [], 10)[0]:
            raise TimeoutError('Xvfb startup')
        env['DISPLAY'] = ':' + str(int(display.readline()))
    app = None
    wm = start('openbox', '--sm-disable')
    wait('Openbox ready', lambda: x('get_desktop', optional=True))
    project.write_text(json.dumps(seed))
    title_crop = '260x19+73+4'
    try:
        clean = launch()
        capture(editor, 'opened')
        def video_settings(theme):
            click(editor, 37, 35)
            text(editor, '205x19+8+185', 40)
            click(editor, 64, 201)
            video = wait('video settings', lambda: active() if title(active()) == 'SVVM — 動画設定' else None)
            text(video, '310x32+10+35', 60)
            capture(video, 'video-' + theme)
            background = pixels(video, '1x1+2+100')
            assert background == pixels(video, '1x1+13+300'), 'nested frame or dimmed margin'
            dismiss(video)
            return background
        light = video_settings('normalcolor')
        click(editor, 385, 35)
        manager = wait('plugin manager', lambda: active() if title(active()) == 'SVVM — プラグイン管理' else None)
        for height in (380, 880):
            x('windowsize', '--sync', manager, 980, height)
            text(manager, f'95x32+885+{height-36}', 15)
            capture(manager, f'manager-{height}')
        dismiss(manager)
        dialog = tools(0)
        text(dialog, '165x48+31+34')
        capture(dialog, 'production')
        header = '340x22+209+43'
        headers = {text(dialog, header, 15)}
        for row in range(2, 24):
            click(dialog, 95, 28 + 6 + 23 * row + 11)
            wait(f'production form {row}', lambda: pixels(dialog, header) not in headers)
            headers.add(text(dialog, header, 15))
            capture(dialog, f'form-{row}')
            if row in (15, 21, 22, 23):
                extension = {22: 'object', 23: 'aup2'}.get(row, 'exo')
                target = out / f'editor-{row}.{extension}'
                click(dialog, 445, 84)
                x('type', '--delay', 3, str(target))
                click(dialog, 231, 119)
                wait(f'export {target.name}', target.is_file)
                inspected = json.loads(run(str(binary), '--inspect-' + extension, str(target)))
                items = inspected['objects' if row == 23 else 'clips']
                assert not inspected['unsupported'] and items[0]['text'] == caption['name'], inspected
                text(dialog, '220x26+208+135', 30)
        last_row = 39
        x('mousemove', '--window', dialog, 95, 540, 'click', '--repeat', last_row - 20, 5)
        for row in range(24, last_row + 1):
            click(dialog, 95, 600 - 6 - 12 - (last_row - row) * 23)
            wait(f'production form {row}', lambda: pixels(dialog, header) not in headers)
            headers.add(text(dialog, header, 15))
            capture(dialog, f'form-{row}')
            if row == 36:
                click(dialog, 231, 119)
                wait('RGB parade', lambda: pixels(dialog, '420x225+261+258').count(13) > 30000)
                capture(dialog, 'video-scopes')
        x('mousemove', '--window', dialog, 95, 180, 'click', '--repeat', last_row - 20, 4)
        click(dialog, 95, 28 + 6 + 23 + 11)
        # Shapes has eleven 26px fields, unlike the initial eight-field Letters form.
        text(dialog, '170x24+210+382', 20)
        capture(dialog, 'shapes')
        click(dialog, 6 + 194 + 8 + 28, 28 + 6 + 8 + 24 + 11 * (26 + 5) + 10 + 11)
        text(dialog, '475x26+208+447', 150)
        capture(dialog, 'applied')
        dismiss(dialog)
        wait('dirty filename', lambda: pixels(editor, title_crop) != clean)
        save(8)
        shutil.copyfile(project, out / 'generated.json')
        capture(editor, 'generated')
        # Undo belongs to this editor session, not the serialized project.
        x('key', 'ctrl+z')
        wait('undo marked project dirty', lambda: pixels(editor, title_crop) != clean)
        save(0)
        shutil.copyfile(project, out / 'undone.json')
        capture(editor, 'undone')
        check_unsaved_close()
        shutil.copyfile(out / 'generated.json', project)
        if launch() != clean:
            raise AssertionError('Project filename changed after reload')
        save(8)
        capture(editor, 'reloaded')
        close_editor()
        workspace = settings.with_name('workspace.json')
        state = json.loads(workspace.read_text()) if workspace.exists() else {}
        workspace.write_text(json.dumps(dict(state, theme='black')))
        launch()
        assert video_settings('black') != light, 'dialog background ignored theme'
        capture(editor, 'editor-black')
        dialog = tools(2)
        text(dialog, '510x65+12+66', 250)
        capture(dialog, 'obs')
        dismiss(dialog)
        cloud = tools(3)
        text(cloud, '560x90+15+10', 250)
        capture(cloud, 'cloud')
        dismiss(cloud, 'alt+F4')
        for index, command in enumerate(('commentary', 'layout', 'mix-voice', 'title', 'meter', 'dissolve', 'mix'), 5):
            dialog = tools(index)
            text(dialog, '510x120+12+32', 120)
            capture(dialog, 'studio-' + command)
            dismiss(dialog)
        close_editor()
    except Exception:
        run(*image, '-silent', '-window', 'root', str(out / 'failure.png'), optional=True)
        raise
