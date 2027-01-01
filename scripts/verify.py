"""Check packaging invariants without building the application."""
import json
import pathlib
import tomllib
import xml.etree.ElementTree as ET

root = pathlib.Path(__file__).resolve().parents[1]
app = 'io.github.secure_code_jpg.plain-clean'
manifest = json.loads((root / f'{app}.json').read_text())
assert manifest['app-id'] == app
assert manifest['finish-args'] == ['--socket=wayland']
assert manifest['build-options']['env']['CARGO_NET_OFFLINE'] == 'true'
cargo = tomllib.loads((root / 'Cargo.toml').read_text())
assert cargo['package']['license'] == 'GPL-3.0-only'
gui = cargo['dependencies']['eframe']
assert gui['default-features'] is False
assert set(gui['features']) == {'glow', 'wayland', 'default_fonts'}
lock = tomllib.loads((root / 'Cargo.lock').read_text())
for package in lock['package']:
    if 'source' in package:
        assert package['source'] == 'registry+https://github.com/rust-lang/crates.io-index'
        assert len(bytes.fromhex(package['checksum'])) == 32
for dep, config in cargo['dependencies'].items():
    version = config if type(config) is str else config['version']
    assert any(p['name'] == dep and '=' + p['version'] == version for p in lock['package'])
meta = ET.parse(root / 'data' / f'{app}.metainfo.xml')
assert meta.findtext('id') == app
assert meta.findtext('project_license') == cargo['package']['license']
assert meta.findtext('launchable') == app + '.desktop'
ET.parse(root / 'data' / f'{app}.svg')
desktop = (root / 'data' / f'{app}.desktop').read_text().splitlines()
assert 'Exec=' + manifest['command'] + ' %F' in desktop
assert 'exec /app/libexec/plain-clean "$@"' in (root / 'data' / 'launch').read_text().splitlines()
types = next(line for line in desktop if line.startswith('MimeType=')).split('=', 1)[1]
supported = set(types.rstrip(';').split(';'))
assert {'image/jpeg', 'image/png', 'audio/mpeg', 'audio/ogg',
        'image/x-portable-arbitrarymap', 'application/vnd.oasis.opendocument.text'} <= supported
assert {'application/vnd.oasis.opendocument.text-template',
        'application/vnd.oasis.opendocument.spreadsheet-template',
        'application/vnd.oasis.opendocument.presentation-template',
        'application/vnd.oasis.opendocument.graphics-template',
        'application/vnd.openxmlformats-officedocument.wordprocessingml.template',
        'application/vnd.openxmlformats-officedocument.spreadsheetml.template',
        'application/vnd.openxmlformats-officedocument.presentationml.template',
        'application/vnd.openxmlformats-officedocument.presentationml.slideshow'} <= supported
assert {
    'application/vnd.oasis.opendocument.text-flat-xml',
    'application/vnd.oasis.opendocument.spreadsheet-flat-xml',
    'application/vnd.oasis.opendocument.presentation-flat-xml',
    'application/vnd.oasis.opendocument.graphics-flat-xml',
    'application/vnd.ms-visio.drawing.main+xml',
    'application/vnd.ms-visio.stencil.main+xml',
    'application/vnd.ms-visio.template.main+xml',
    'application/x-drawio',
    'application/x-krita',
    'image/x-exr',
    'image/svg+xml-compressed',
    'model/obj',
    'model/mtl',
    'audio/mp2',
    'audio/x-speex+ogg',
    'audio/x-speex',
    'audio/x-wavpack',
    'audio/x-ape',
    'application/xspf+xml',
    'application/x-cue',
    'application/vnd.garmin.tcx+xml',
} <= supported
assert 'application/octet-stream' not in supported and 'inode/directory' not in supported
ET.parse(root / 'data' / f'{app}.xml')
assert app in (root / 'src' / 'main.rs').read_text()
print('Verified the Wayland-only manifest, dependency pins, license and desktop integration.')
