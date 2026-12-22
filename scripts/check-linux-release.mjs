// Unpacks the Linux packages and checks what a user would install, then
// launches both copies on a throwaway profile.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import assert from 'node:assert/strict'

const { version } = JSON.parse(readFileSync('package.json'))
const appImage = resolve('release', `Hover-${version}-x86_64.AppImage`)
const deb = resolve('release', `Hover-${version}-amd64.deb`)
const stage = mkdtempSync(join(tmpdir(), 'hover-linux-check-'))
const run = (file, args, options) => execFileSync(file, args, { encoding: 'utf8', maxBuffer: 1 << 28, ...options })

// Ubuntu 24.04 ships glibc 2.39, which the package also declares.
const GLIBC = 39

function checkTree(usr) {
  const binary = join(usr, 'bin/hover')
  const bytes = readFileSync(binary)
  assert.equal(bytes.readUInt32BE(0), 0x7f454c46, 'Expected an ELF executable')
  assert.equal(bytes.readUInt16LE(18), 0x3e, 'Expected an x64 executable')
  assert(statSync(binary).mode & 0o111, 'The executable bit is missing')
  for (const [, minor] of bytes.toString('latin1').matchAll(/GLIBC_2\.(\d+)/g))
    assert(Number(minor) <= GLIBC, `Needs glibc 2.${minor}. Build on Ubuntu 24.04`)
  const entry = readFileSync(join(usr, 'share/applications/hover.desktop'), 'utf8').split('\n')
  for (const line of ['Name=Hover', 'Exec=hover', 'Icon=hover', 'Terminal=false'])
    assert(entry.includes(line), 'The desktop entry is missing ' + line)
  for (const size of [32, 48, 64, 128, 256, 512]) {
    const png = readFileSync(join(usr, `share/icons/hicolor/${size}x${size}/apps/hover.png`))
    assert.equal(png.readUInt32BE(16), size, 'Wrong icon size')
  }
  return binary
}
function launch(file) {
  assert.equal(run(file, ['--version']).trim(), 'Hover ' + version)
  run(process.execPath, ['scripts/launch-smoke.mjs', file, '--timeout', '120'], { stdio: 'inherit' })
}
try {
  const unpacked = join(stage, 'deb')
  mkdirSync(join(unpacked, 'control'), { recursive: true })
  run('ar', ['x', deb], { cwd: unpacked })
  run('tar', ['-xzf', 'data.tar.gz'], { cwd: unpacked })
  run('tar', ['-xzf', 'control.tar.gz', '-C', 'control'], { cwd: unpacked })
  const control = readFileSync(join(unpacked, 'control/control'), 'utf8')
  for (const line of ['Package: hover', 'Version: ' + version, 'Architecture: amd64'])
    assert(control.split('\n').includes(line), 'The package metadata is missing ' + line)
  assert.match(control, /^Depends: .*libwebkit2gtk-4\.1-0/m)
  const installed = checkTree(join(unpacked, 'usr'))

  assert(statSync(appImage).mode & 0o111, 'The AppImage is not executable')
  run(appImage, ['--appimage-extract'], { cwd: stage })
  const appDir = join(stage, 'squashfs-root')
  checkTree(join(appDir, 'usr'))
  for (const name of ['AppRun', 'hover.desktop', 'hover.png', '.DirIcon'])
    assert(existsSync(join(appDir, name)), 'The AppImage is missing ' + name)

  launch(installed)
  // Containers have no FUSE to mount the image, so start its unpacked copy.
  launch(existsSync('/dev/fuse') ? appImage : join(appDir, 'AppRun'))
  console.log('Verified the Linux packages for ' + version)
} finally {
  rmSync(stage, { recursive: true, force: true })
}
