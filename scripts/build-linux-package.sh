#!/usr/bin/env bash
# Builds the Linux x64 AppImage and .deb into release/.
#
#   scripts/build-linux-package.sh
#
# Packages are always built against Ubuntu 24.04, because a binary linked on a
# newer distribution does not start on older ones. On any other host the same
# script runs again inside an Ubuntu 24.04 container and needs only Docker.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd -P)
test "$(uname -sm)" = 'Linux x86_64' || { echo 'Build these packages on Linux x64.' >&2; exit 1; }

if ! (. /etc/os-release && test "$ID:$VERSION_ID" = ubuntu:24.04); then
  mkdir -p release
  exec docker run --rm \
    -v "$root":/src:ro \
    -v "$root/release":/out \
    -v hover-linux-cargo:/root/.cargo/registry \
    -v hover-linux-target:/work/app/src-rust/target \
    -e HOVER_RUST="${HOVER_RUST:-1.100.0}" \
    -e OWNER="$(id -u):$(id -g)" \
    ubuntu:24.04 bash -euo pipefail -c '
      export DEBIAN_FRONTEND=noninteractive
      apt-get update -qq
      apt-get install -y -qq --no-install-recommends ca-certificates curl build-essential pkg-config file \
        libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev patchelf \
        gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
        xvfb xauth xdg-utils dbus-x11 >/dev/null
      curl -fsSL https://deb.nodesource.com/setup_24.x | bash - >/dev/null
      apt-get install -y -qq nodejs >/dev/null
      curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$HOVER_RUST" >/dev/null
      . "$HOME/.cargo/env"
      cd /work/app
      tar -C /src --exclude=./src-rust/target --exclude=./node_modules --exclude=./dist --exclude=./release --exclude=./.git -cf - . | tar -xf -
      npm ci --ignore-scripts --no-audit --no-fund >/dev/null
      scripts/build-linux-package.sh
      for file in release/Hover-*; do
        install -o "${OWNER%:*}" -g "${OWNER#*:}" -m "$(stat -c %a "$file")" "$file" /out/
      done
    '
fi

version=$(node -p 'require("./package.json").version')
stage=$(mktemp -d /tmp/hover-linux.XXXXXXXX)
trap 'rm -rf -- "$stage"' EXIT

# Tauri downloads its AppImage tools without checking them. Seed its cache with
# verified copies so that it never fetches its own.
tools="$stage/cache/tauri"
fetch() {
  mkdir -p "$(dirname "$2")"
  curl -fsSL --retry 3 -o "$2" "https://github.com/$1"
  echo "$3  $2" | sha256sum --check --quiet
  chmod +x "$2"
}
fetch tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64 \
  "$tools/AppRun-x86_64" f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f
fetch tauri-apps/binary-releases/releases/download/linuxdeploy-07333c6/linuxdeploy-x86_64.AppImage \
  "$tools/linuxdeploy-07333c6-x86_64/linuxdeploy-07333c6-x86_64.AppImage" 36a2d7e274d12e1050d0e9ecfe11d339ed54720b2bec464c286d53f8b07f5c62
fetch linuxdeploy/linuxdeploy-plugin-appimage/releases/download/1-alpha-20250213-1/linuxdeploy-plugin-appimage-x86_64.AppImage \
  "$tools/linuxdeploy-plugin-appimage-x86_64/linuxdeploy-plugin-appimage.AppImage" 992d502a248e14ab185448ddf6f6e7d25558cb84d4623c354c3af350c25fccb3
fetch AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
  "$stage/runtime" 2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

# The product name sets the package and .desktop file names. The desktop entry
# template carries the name people see.
node --input-type=module - "$stage" <<'JS'
import { Resvg } from '@resvg/resvg-js'
import { readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
const stage = process.argv[2]
const svg = readFileSync('scripts/brand.svg', 'utf8')
const icon = [512, 256, 128, 64, 48, 32].map((size) => {
  const file = join(stage, size + '.png')
  writeFileSync(file, new Resvg(svg, { fitTo: { mode: 'width', value: size } }).render().asPng())
  return file
})
const config = {
  productName: 'hover',
  mainBinaryName: 'hover',
  bundle: {
    icon,
    category: 'Utility',
    linux: {
      deb: { desktopTemplate: resolve('scripts/hover.desktop'), depends: ['libc6 (>= 2.39)', 'xdg-utils'] },
      appimage: { bundleMediaFramework: true },
    },
  },
}
writeFileSync(join(stage, 'linux.json'), JSON.stringify(config))
JS

export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/builder"$'\x1f'"--remap-path-prefix=/tmp=/stage"
export CFLAGS="-ffile-prefix-map=$HOME=/builder"
XDG_CACHE_HOME="$stage/cache" LDAI_RUNTIME_FILE="$stage/runtime" \
  node scripts/bundle.mjs --bundles deb,appimage --config "$stage/linux.json" \
  --features custom-protocol --ci -- --locked

mkdir -p release
install -m 755 "src-rust/target/release/bundle/appimage/hover_${version}_amd64.AppImage" "release/Hover-$version-x86_64.AppImage"
install -m 644 "src-rust/target/release/bundle/deb/hover_${version}_amd64.deb" "release/Hover-$version-amd64.deb"
node scripts/check-linux-release.mjs
