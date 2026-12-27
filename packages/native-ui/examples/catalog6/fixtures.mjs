/**
 * What the functions of the example answer: a worker that lives in files/.
 *
 *   createTestHost({ bundle, ns: 'catalog6', calls })
 *
 * A host whose tests are not JavaScript reads the same from
 * dist/fixtures.json and dist/files/, which build.mjs writes (README.md).
 */
import { readdirSync, readFileSync } from 'node:fs'
import { dirname, extname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const dir = join(dirname(fileURLToPath(import.meta.url)), 'files')
const MIME = {
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.webp': 'image/webp',
  '.gif': 'image/gif',
  '.mp4': 'video/mp4',
  '.webm': 'video/webm',
  '.html': 'text/html',
  '.txt': 'text/plain',
}

/** The functions of the example, all of `catalog6::`. */
export const FN = {
  /** `{path, offset, length}` → a part of the file (catalog.json › media.file). */
  file: 'catalog6::file',
  /** `{session, seq, pcm16, last}`: a chunk of a recording. Answers null. */
  sound: 'catalog6::sound',
  /** What RemoteScreen's wire names: events and an answer that carry a frame, then two that answer null. */
  frames: 'catalog6::on-frame',
  seed: 'catalog6::screen::frame',
  start: 'catalog6::screen::start',
  input: 'catalog6::screen::input',
}

/** The files by path: `{mime, bytes}`. */
export const files = Object.fromEntries(
  readdirSync(dir)
    .sort()
    .map((name) => [name, { mime: MIME[extname(name)], bytes: readFileSync(join(dir, name)) }]),
)
// The start of a picture, as if it were all of it.
files['torn.png'] = { mime: 'image/png', bytes: files['cart-after.png'].bytes.subarray(0, 3000) }

/**
 * The page that tries to get out, what a test writes over in it (the address
 * it serves, the end of the host names: outside.mjs, README.md), and the
 * headers of the box (catalog.json › media.sealed): the policy, which every
 * host sends with every page, and `connection-allowlist`, one more lock that a
 * host may send, once it measured that the page stays when a link is pressed.
 */
export const sealed = {
  path: 'sealed.html',
  placeholder: '__OUT__',
  names: '__NAMES__',
  headers: {
    'content-security-policy':
      "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' blob:; style-src 'unsafe-inline'; " +
      "img-src data: blob:; media-src data: blob:; font-src data:; worker-src blob:; form-action 'none'; " +
      "base-uri 'none'; sandbox allow-scripts",
    'connection-allowlist': '()',
  },
}

/** Paths the function throws at. */
export const errors = { 'missing.png': { code: 'not_found', message: 'There is no missing.png' } }
/** Paths with one answer, whatever part is asked. */
export const fixed = { 'too-big.png': { data: 'iVBORw0KGgo=', size: 9_000_000, mime: 'image/png' } }
/** Paths that never answer: what a picture on its way looks like. */
export const never = ['never.png']

/** What the other functions answer. */
export const answers = { [FN.sound]: null, [FN.start]: null, [FN.input]: null }

/** A frame of `catalog6::on-frame`: the screen of the warehouse, before `Confirm receipt` or after it (`done`). */
export function frame(session, seq = 1, done = false) {
  const { bytes } = files[done ? 'delivery-done.jpg' : 'delivery.jpg']
  return { frame: bytes.toString('base64'), width: 1280, height: 800, frame_seq: seq, session_id: session }
}

function file({ path, offset, length }) {
  if (never.includes(path)) return new Promise(() => {})
  if (Object.hasOwn(fixed, path)) return fixed[path]
  const found = Object.hasOwn(files, path) ? files[path] : null
  if (!found) {
    const { code, message } = errors[path] ?? { code: 'not_found', message: `There is no ${path}` }
    throw Object.assign(new Error(message), { code })
  }
  const { bytes, mime } = found
  return { data: bytes.subarray(offset, offset + length).toString('base64'), size: bytes.length, mime }
}

/**
 * `calls` of createTestHost.
 * @type {Record<string, any>}
 */
export const calls = { ...answers, [FN.file]: file, [FN.seed]: ({ session_id }) => frame(session_id) }
