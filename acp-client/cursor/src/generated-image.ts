import { closeSync, constants, fstatSync, openSync, readSync, realpathSync, statSync } from 'node:fs'
import { homedir } from 'node:os'
import { isAbsolute, join, relative, sep } from 'node:path'
import type { Picture } from './sdk.ts'

// The worker's decoded attachment limit (src/media.rs).
const MAX_BYTES = 11 * 1024 * 1024

function mimeOf(bytes: Buffer): string | undefined {
  if (bytes.subarray(0, 8).equals(Buffer.from('89504e470d0a1a0a', 'hex'))) return 'image/png'
  if (bytes.subarray(0, 3).equals(Buffer.from('ffd8ff', 'hex'))) return 'image/jpeg'
  const head = bytes.toString('latin1', 0, 12)
  if (head.startsWith('GIF87a') || head.startsWith('GIF89a')) return 'image/gif'
  if (head.startsWith('RIFF') && head.slice(8) === 'WEBP') return 'image/webp'
}

/** Only Cursor's saved assets. Anchor at home so even a link in place of .cursor is refused. */
function assetPath(path: string): string | undefined {
  if (!isAbsolute(path)) return
  const home = homedir()
  const projects = join('.cursor', 'projects')
  const parts = relative(join(home, projects), path).split(sep)
  if (parts.length !== 3 || parts[0] === '..' || parts[1] !== 'assets') return
  if (join(home, projects, ...parts) !== path) return
  const expected = join(realpathSync.native(home), projects, ...parts)
  if (realpathSync.native(path) === expected) return expected
}

function readPicture(path: string): Picture | undefined {
  const fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
  try {
    const file = fstatSync(fd)
    if (!file.isFile() || file.nlink !== 1 || file.size <= 0 || file.size > MAX_BYTES) return
    // Check the open file too, in case a directory changed between lookup and open.
    if (process.platform === 'linux') {
      if (realpathSync.native(`/proc/self/fd/${fd}`) !== path) return
    } else {
      const current = statSync(path)
      if (current.dev !== file.dev || current.ino !== file.ino || realpathSync.native(path) !== path) return
    }
    // Bound the read even if the file grows after the size check.
    const bytes = Buffer.alloc(file.size)
    for (let offset = 0; offset < bytes.length; ) {
      const count = readSync(fd, bytes, offset, bytes.length - offset, null)
      if (!count) return
      offset += count
    }
    const mimeType = mimeOf(bytes)
    if (mimeType) return { mimeType, data: bytes.toString('base64') }
  } finally {
    closeSync(fd)
  }
}

export function generatedImage(saved: unknown): Picture | undefined {
  if (typeof saved !== 'string') return
  try {
    const path = assetPath(saved)
    if (path) return readPicture(path)
  } catch {
    // A missing or unreadable picture leaves the ordinary text card.
  }
}
