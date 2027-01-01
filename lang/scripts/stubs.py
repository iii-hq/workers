"""The names that the compiler takes from macOS, for a linker on another system: stubs.py <out folder>"""
import os, sys
here = os.path.dirname(os.path.abspath(__file__)); out = sys.argv[1]; names = {}
for l in open(here + '/macos.txt'):
    lib, name = l.split(); names.setdefault(lib, []).append(name)
where = {'libiconv': 'libiconv.2.dylib', 'libobjc': 'libobjc.A.dylib'}
for lib, n in names.items():
    sys_ = f'/usr/lib/{where[lib]}' if lib in where else f'/System/Library/Frameworks/{lib}.framework/Versions/A/{lib}'
    to = f'{out}/{lib}.tbd' if lib in where else f'{out}/{lib}.framework/{lib}.tbd'; os.makedirs(os.path.dirname(to), exist_ok=True)
    open(to, 'w').write(f"--- !tapi-tbd\ntbd-version: 4\ntargets: [ x86_64-macos, arm64-macos ]\ninstall-name: '{sys_}'\nexports:\n  - targets: [ x86_64-macos, arm64-macos ]\n    symbols: [ {', '.join(n)} ]\n...\n")
