"""Prepare layered PSD portraits for SVVM, including ずんだもん立ち絵素材 2.3."""
import argparse
import json
from io import BytesIO
from pathlib import Path
from shutil import copyfile
from tempfile import TemporaryDirectory
from zipfile import BadZipFile, ZipFile

from psd_tools import PSDImage

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('archive', type=Path, help='portrait ZIP or PSD')
parser.add_argument('output', type=Path, nargs='?', help='new directory for portrait PNGs and speakers.json')
parser.add_argument('--list-layers', action='store_true', help='show available groups and choices without writing files')
parser.add_argument('--mouth-group', help='path to a group of alternative mouth layers, e.g. Face/Mouth')
parser.add_argument('--eyes-group', help='path to an optional group of alternative eye layers')
parser.add_argument('--part', action='append', default=[], metavar='GROUP=LAYER',
                    help='select an independent alternative, e.g. Face/Brows=Angry (repeatable)')
for key in ('brow', 'eyes', 'blink', 'closed', 'open'):
    parser.add_argument('--' + key)
parser.add_argument('--simple-mouth', action='store_true', help='only generate open and closed mouth poses')
vowels = {'a': '*ほあー', 'i': '*んへー', 'u': '*ゆ', 'e': '*ほあ', 'o': '*お'}
for vowel in vowels:
    parser.add_argument(f'--mouth-{vowel}', help=f'!口 layer for {vowel}')
parser.add_argument('--left-arm', help='!左腕 under *服装1')
parser.add_argument('--right-arm', help='!右腕 under *服装1')
parser.add_argument('--complexion', help='!顔色')
parser.add_argument('--symbol', action='append', default=[], help='記号など (repeat to combine)')
args = parser.parse_args()
if args.simple_mouth and any(getattr(args, 'mouth_' + v) is not None for v in vowels):
    parser.error('--simple-mouth cannot be combined with --mouth-*')
if not args.list_layers and (not args.output or args.output.exists()):
    parser.error('choose a new output directory')
limit = 64 * 1024 * 1024

def read_psd(stream):
    header = stream.read(26)
    if len(header) != 26 or header[:4] != b'8BPS':
        parser.error('PSD ファイルを読み込めません。')
    # Check before decoding layers or allocating the composite.
    if int.from_bytes(header[14:18], 'big') * int.from_bytes(header[18:22], 'big') > 16_000_000:
        parser.error('PSD のキャンバスが 1600 万画素を超えています。')
    stream.seek(0)
    return PSDImage.open(stream)


if args.archive.suffix.lower() == '.psd':
    if args.archive.stat().st_size > limit:
        parser.error('expected a PSD up to 64 MiB')
    with args.archive.open('rb') as stream:
        psd = read_psd(stream)
else:
    try:
        with ZipFile(args.archive, metadata_encoding='cp932') as archive:
            files = [f for f in archive.infolist() if f.filename.lower().endswith('.psd')]
            if len(files) != 1 or files[0].file_size > limit:
                parser.error('expected one PSD (up to 64 MiB) in the portrait archive')
            psd = read_psd(BytesIO(archive.read(files[0])))
    except BadZipFile:
        parser.error('ZIP ファイルを読み込めません。')

if args.list_layers:
    def show(parent, depth):
        for layer in parent:
            print('  ' * depth + layer.name)
            if layer.is_group():
                show(layer, depth + 1)
    show(psd, 0)
    parser.exit()


def unique(parent, name):
    matches = [layer for layer in parent if layer.name == name]
    if len(matches) != 1:
        parser.error(f'missing or ambiguous layer {name}; check --list-layers')
    return matches[0]


def normalized(name):
    return name.strip().lstrip('!*+').casefold()


def find_group(path, aliases):
    if path:
        group = psd
        for name in path.split('/'):
            group = unique(group, name)
            if not group.is_group():
                parser.error(f'{path} is not a layer group')
        return group
    matches = [g for g in psd.descendants() if g.is_group() and normalized(g.name) in aliases]
    visible = [g for g in matches if g.is_visible()]
    if len(visible) == 1:
        return visible[0]
    if len(matches) > 1:
        parser.error('ambiguous groups; specify --mouth-group or --eyes-group')
    return next(iter(matches), None)


def group_path(group, optional=False):
    names = []
    while group is not psd:
        if not group.name or '/' in group.name or sum(c.name == group.name for c in group.parent) != 1:
            if optional:
                return None
            parser.error('group names must be unique among siblings, nonempty and cannot contain /')
        names.append(group.name)
        group = group.parent
    return '/'.join(reversed(names))


def select(group, choice, parent=psd):
    layers = unique(parent, group)
    choose(layers, choice, False)


def choose(layers, choice, generic):
    chosen = unique(layers, choice)
    parent = layers
    while parent is not psd:
        parent.visible = True
        parent = parent.parent
    for layer in layers:
        if generic or layer.name.startswith('*') or layer is chosen:
            layer.visible = layer is chosen


def overlaps(first, second):
    return (first is second or any(g is second for g in first.descendants())
            or any(g is first for g in second.descendants()))


def extra_parts(mouth, eyes):
    # Never turn an arbitrary stack of visible layers into mutually exclusive poses.
    aliases = {'眉', 'まゆ', '眉毛', 'brow', 'brows', 'eyebrows', '服', '衣装', '服装', 'outfit',
               'clothes', '左腕', '右腕', 'left arm', 'right arm', '髪', '髪型', 'hair', 'hairstyle',
               '顔色', '頬', 'cheeks', 'complexion', '帽子', 'hat', 'アクセサリー', 'accessory'}
    selected = []
    parts = []

    def add(group, choice, explicit):
        if not explicit and (not group.is_visible() or normalized(group.name) not in aliases):
            return
        path = group_path(group, optional=not explicit)
        if not path or '=' in path:
            return
        for other in (mouth, eyes, *selected):
            if other is not None and overlaps(group, other):
                if explicit:
                    parser.error(f'{path}: overlapping part groups')
                return
        names = [layer.name for layer in group]
        if len(names) < 2 or not all(names) or len(set(names)) != len(names):
            if explicit:
                parser.error(f'{path}: expected at least two distinctly named alternatives')
            return
        if explicit:
            choose(group, choice, True)
        else:
            visible = [layer.name for layer in group if layer.visible]
            if len(visible) != 1:
                return
            choice = visible[0]
        selected.append(group)
        parts.append({'key': 'part:' + path, 'choices': names, 'value': choice})

    for assignment in args.part:
        path, sep, choice = assignment.partition('=')
        if not path or not sep or not choice:
            parser.error('expected --part GROUP=LAYER')
        add(find_group(path, ()), choice, True)
    for group in psd.descendants():
        if group.is_group():
            add(group, None, False)
    return parts


def generic_parts():
    mouth = find_group(args.mouth_group, {'mouth', 'mouths', '口', 'くち', '口パク', '口元'})
    eyes = find_group(args.eyes_group, {'eye', 'eyes', '目', '眼', 'まばたき', '目パチ'})
    if mouth is None:
        parser.error('口グループが見つかりません。--mouth-group で指定してください。')
    if eyes is not None and overlaps(mouth, eyes):
        parser.error('口と目には独立したグループを指定してください。')
    if args.brow or args.symbol or args.complexion or args.left_arm or args.right_arm:
        parser.error('arm, brow, symbol and complexion options require the Zundamon preset')
    if eyes is None and (args.eyes or args.blink):
        parser.error('specify --eyes-group for eye choices')
    parts = []
    def pair(group, keys, labels):
        names = [layer.name for layer in group]
        if len(names) < 2 or len(set(names)) != len(names) or not all(names):
            parser.error(f'{group.name}: 名前の異なる差分レイヤーが2枚以上必要です。')
        visible = next((layer.name for layer in group if layer.visible), names[0])
        values = [getattr(args, key) or next((n for n in names if normalized(n) in options), None)
                  for key, options in zip(keys, labels)]
        if values[0] is None:
            values[0] = visible if visible != values[1] else next(n for n in names if n != values[1])
        if values[1] is None:
            values[1] = next(n for n in names if n != values[0])
        for key, value in zip(keys, values):
            unique(group, value)
            parts.append({'key': key, 'choices': names, 'value': value})
        return dict(zip(keys, values))
    mouths = pair(mouth, ('closed', 'open'), (
        {'閉', '閉じ', '閉じ口', '口閉じ', 'ん', 'closed', 'close', 'mouth closed'},
        {'開', '開き', '開き口', '口開き', 'あ', 'open', 'mouth open'}))
    if eyes is not None:
        pair(eyes, ('eyes', 'blink'), ({'開', '通常', '開き', 'open', 'normal'}, {'閉', '閉じ', 'まばたき', 'blink', 'closed', 'close'}))
    if not args.simple_mouth:
        mapped = {v: getattr(args, 'mouth_' + v) or next((l.name for l in mouth if normalized(l.name) in (v, kana)), None)
                  for v, kana in zip(vowels, 'あいうえお')}
        if all(mapped.values()) or any(getattr(args, 'mouth_' + v) for v in vowels):
            for v, choice in mapped.items():
                choice = choice or mouths['open']
                unique(mouth, choice)
                mouths[v] = choice
                parts.append({'key': 'mouth-' + v, 'choices': parts[0]['choices'], 'value': choice})
    parts.extend(extra_parts(mouth, eyes))
    groups = {'mouth': group_path(mouth)}
    if eyes is not None:
        groups['eyes'] = group_path(eyes)
    return mouth, eyes, mouths, {'parts': parts, 'symbols': [], 'groups': groups}


def render(mouth, eyes, mouths, recipe):
    generic = 'groups' in recipe
    recipe['source'] = str(args.archive.resolve())
    encoded = json.dumps(recipe, ensure_ascii=False).encode()
    if len(encoded) > 65536:
        parser.error('PSD パーツの設定が 64 KiB を超えています。')
    values = {p['key']: p['value'] for p in recipe['parts']}
    states = [('', None)] if eyes is None else [('', values['eyes']), ('blink-', values['blink'])]
    with TemporaryDirectory(dir=args.output.parent) as tmp:
        folder = Path(tmp) / 'portrait'
        folder.mkdir()
        rendered = {}
        for prefix, eye in states:
            if eyes is not None:
                choose(eyes, eye, generic)
            for name, pose in mouths.items():
                path = folder / f'{prefix}{name}.png'
                if (eye, pose) in rendered:
                    copyfile(rendered[eye, pose], path)
                    continue
                choose(mouth, pose, generic)
                psd.composite(ignore_preview=True).save(path)
                rendered[eye, pose] = path
        character = args.archive.stem if generic else 'ずんだもん'
        profiles = {character: {'style': 3, 'portrait': str(args.output.resolve())}}
        (folder / 'speakers.json').write_text(json.dumps(profiles, ensure_ascii=False) + '\n', encoding='utf-8')
        (folder / ('portrait.json' if generic else 'zundamon.json')).write_bytes(encoded)
        folder.rename(args.output)
    print(args.output.resolve())


preset = {'!眉', '!目', '!口', '*服装1'} <= {g.name for g in psd if g.is_group()}
if args.mouth_group or args.eyes_group or not preset:
    render(*generic_parts())
    parser.exit()

if args.part:
    parser.error('--part is for generic PSDs; use --brow, --left-arm, --right-arm, --complexion or --symbol for Zundamon')
args.brow = args.brow or '*普通眉'
args.eyes = args.eyes or '*目セット'
args.blink = args.blink or '*UU'
args.closed = args.closed or '*むふ'
args.open = args.open or '*ほあー'


for group, choice in [('!左腕', args.left_arm), ('!右腕', args.right_arm)]:
    if choice:
        outfit = unique(psd, '*服装1')
        if not outfit.visible:
            parser.error('arm selection requires visible *服装1')
        select(group, choice, outfit)
if args.complexion:
    select('!顔色', args.complexion)
symbol_choices = [layer.name for group in psd if group.name == '記号など' and group.is_group() for layer in group]
if args.symbol:
    symbols = unique(psd, '記号など')
    symbols.visible = True
    for symbol in args.symbol:
        unique(symbols, symbol).visible = True


def part(key, group, parent=psd):
    layers = unique(parent, group)
    choices = [layer.name for layer in layers if layer.name.startswith('*')]
    value = getattr(args, key) or next((layer.name for layer in layers if layer.visible and layer.name in choices), None)
    if value and value not in choices:
        choices.append(value)
    return {'key': key.replace('_', '-'), 'choices': choices, 'value': value}


parts = [part('brow', '!眉'), part('eyes', '!目'), part('blink', '!目'),
         part('closed', '!口'), part('open', '!口')]
mouths = {'closed': args.closed, 'open': args.open}
if not args.simple_mouth:
    for vowel, default in vowels.items():
        key = 'mouth_' + vowel
        choice = getattr(args, key) or default
        unique(unique(psd, '!口'), choice)
        mouths[vowel] = choice
        parts.append({'key': 'mouth-' + vowel, 'choices': parts[4]['choices'], 'value': choice})
for group in psd:
    if group.name == '*服装1' and group.visible and group.is_group():
        parts.extend([part('left_arm', '!左腕', group), part('right_arm', '!右腕', group)])
    if group.name == '!顔色' and group.is_group():
        parts.append(part('complexion', '!顔色'))
recipe = {'parts': parts, 'symbols': list(dict.fromkeys(args.symbol)), 'symbol_choices': symbol_choices}
select('!眉', args.brow)
render(unique(psd, '!口'), unique(psd, '!目'), mouths, recipe)
