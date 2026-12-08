#!/bin/sh
# Build the browser version into web/dist. Serve that folder, or publish its files.
set -e
cd "$(dirname "$0")/.."
cargo build --release -p superview --target wasm32-unknown-unknown
rm -rf web/dist && mkdir -p web/dist
wasm-bindgen --target web --no-typescript --out-dir web/dist target/wasm32-unknown-unknown/release/superview.wasm
python - <<'P'
import os
d = 'web/dist/'
size = os.path.getsize(d + 'superview_bg.wasm')
open(d + 'index.html', 'w', encoding='utf8', newline='\n').write(open('web/index.html', encoding='utf8').read().replace('WASM_SIZE', str(size)))
P
ls -l web/dist
