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
for dep, config in cargo['dependencies'].items():
    version = config if type(config) is str else config['version']
    assert any(p['name'] == dep and '=' + p['version'] == version for p in lock['package'])
meta = ET.parse(root / 'data' / f'{app}.metainfo.xml')
assert meta.findtext('id') == app
assert meta.findtext('project_license') == cargo['package']['license']
assert meta.findtext('launchable') == app + '.desktop'
ET.parse(root / 'data' / f'{app}.svg')
assert ('Exec=' + manifest['command'] + '\n') in (root / 'data' / f'{app}.desktop').read_text()
assert app in (root / 'src' / 'main.rs').read_text()
print('Verified the Wayland-only manifest, dependency pins, license and desktop integration.')
