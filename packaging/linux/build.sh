#!/usr/bin/env bash
# Reproducible from the workspace, without root access or FUSE.
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ $(uname -sm) == "Linux x86_64" ]] || { echo "Se requiere Linux x86_64" >&2; exit 1; }
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
name="SPC-Deck-$version-x86_64"
cargo build --release --locked --workspace
target="${CARGO_TARGET_DIR:-target}/release"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
app="$tmp/$name"
mkdir -p dist "$app/usr/bin" "$app/usr/share/doc/spcdeck"
install -m755 "$target/spcdeck" "$target/spcdeck-gui" "$app/usr/bin/"
strip "$app/usr/bin/spcdeck" "$app/usr/bin/spcdeck-gui"
install -m755 packaging/linux/AppRun "$app/AppRun"
install -m644 packaging/spcdeck.{desktop,svg} "$app/"
install -m644 apps/spcdeck-gui/assets/spcdeck.png "$app/"
ln -s spcdeck.png "$app/.DirIcon"
install -m644 LICENSE apps/spcdeck-gui/assets/FONT-LICENSE.txt docs/GUIA-0.5.0.md "$app/usr/share/doc/spcdeck/"
tar -C "$tmp" -czf "$tmp/$name.tar.gz" "$name"
mksquashfs "$app" "$tmp/image" -noappend -all-root -no-xattrs -comp zstd -processors 4 -no-progress -quiet
rustc --edition=2021 -O -C strip=symbols packaging/linux/runtime.rs -o "$tmp/runtime"
python3 - "$tmp/runtime" "$tmp/image" "$tmp/$name.AppImage" <<'PY'
import struct, sys, pathlib, shutil
runtime, image, out = map(pathlib.Path, sys.argv[1:])
buf = bytearray(runtime.read_bytes())
assert buf[:6] == b"\x7fELF\x02\x01"
buf[8:11] = b"AI\x02"
offset, = struct.unpack_from("<Q", buf, 40)
size, count = struct.unpack_from("<HH", buf, 58)
assert offset + size * count == len(buf), "Secciones ELF no contiguas"
with out.open("wb") as f, image.open("rb") as squash:
    f.write(buf)
    shutil.copyfileobj(squash, f)
out.chmod(0o755)
PY
"$tmp/$name.AppImage" --cli --version
"$tmp/$name.AppImage" --version
mv "$tmp/$name.AppImage" "$tmp/$name.tar.gz" dist/
