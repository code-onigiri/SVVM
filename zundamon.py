"""Prepare 坂本アヒル's ずんだもん立ち絵素材 2.3 for SVVM, locally."""
import argparse
import json
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import BadZipFile, ZipFile

from psd_tools import PSDImage

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('archive', type=Path, help='portrait ZIP or PSD')
parser.add_argument('output', type=Path, nargs='?', help='new directory for four transparent PNGs and speakers.json')
parser.add_argument('--list-layers', action='store_true', help='show available groups and choices without writing files')
parser.add_argument('--brow', default='*普通眉')
parser.add_argument('--eyes', default='*目セット')
parser.add_argument('--blink', default='*UU')
parser.add_argument('--closed', default='*むふ')
parser.add_argument('--open', default='*ほあー')
parser.add_argument('--left-arm', help='!左腕 under *服装1')
parser.add_argument('--right-arm', help='!右腕 under *服装1')
parser.add_argument('--complexion', help='!顔色')
parser.add_argument('--symbol', action='append', default=[], help='記号など (repeat to combine)')
args = parser.parse_args()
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
    for group in psd:
        if group.is_group():
            print(group.name)
            for layer in group:
                print(f'  {layer.name}')
                if layer.is_group() and layer.name in ('!左腕', '!右腕'):
                    for pose in layer:
                        print(f'    {pose.name}')
    parser.exit()


def unique(parent, name):
    matches = [layer for layer in parent if layer.name == name]
    if len(matches) != 1:
        parser.error(f'missing or ambiguous layer {name}; check --list-layers')
    return matches[0]


def select(group, choice, parent=psd):
    layers = unique(parent, group)
    chosen = unique(layers, choice)
    layers.visible = True
    for layer in layers:
        if layer.name.startswith('*') or layer is chosen:
            layer.visible = layer is chosen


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
for group in psd:
    if group.name == '*服装1' and group.visible and group.is_group():
        parts.extend([part('left_arm', '!左腕', group), part('right_arm', '!右腕', group)])
    if group.name == '!顔色' and group.is_group():
        parts.append(part('complexion', '!顔色'))
recipe = {'source': str(args.archive.resolve()), 'parts': parts,
          'symbols': list(dict.fromkeys(args.symbol)), 'symbol_choices': symbol_choices}


with TemporaryDirectory(dir=args.output.parent) as tmp:
    folder = Path(tmp) / 'portrait'
    folder.mkdir()
    select('!眉', args.brow)
    for prefix, eyes in [('', args.eyes), ('blink-', args.blink)]:
        select('!目', eyes)
        for name, mouth in [('closed', args.closed), ('open', args.open)]:
            select('!口', mouth)
            image = psd.composite(ignore_preview=True)
            image.save(folder / f'{prefix}{name}.png')
    profiles = {'ずんだもん': {'style': 3, 'portrait': str(args.output.resolve())}}
    (folder / 'speakers.json').write_text(json.dumps(profiles, ensure_ascii=False) + '\n', encoding='utf-8')
    (folder / 'zundamon.json').write_text(json.dumps(recipe, ensure_ascii=False) + '\n', encoding='utf-8')
    folder.rename(args.output)
print(args.output.resolve())
