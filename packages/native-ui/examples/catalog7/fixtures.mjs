/**
 * What the functions of the example answer: a worker that lives in files/.
 *
 *   createTestHost({ bundle, ns: 'catalog7', calls })
 *
 * A host whose tests are not JavaScript reads the same from
 * dist/fixtures.json and dist/files/, which build.mjs writes (README.md).
 */
import { readdirSync, readFileSync } from 'node:fs'
import { dirname, extname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const dir = join(dirname(fileURLToPath(import.meta.url)), 'files')
const MIME = { '.webp': 'image/webp', '.html': 'text/html', '.txt': 'text/plain' }

/** The functions of the example, all of `catalog7::`. */
export const FN = {
  /** `{path, offset, length}` → a part of the file (catalog.json › media.file). */
  file: 'catalog7::file',
  /** Draws a picture before it is copied. Answers null. */
  draw: 'catalog7::draw',
}

/** The widths of the picture of the page `widths`, in px. */
export const WIDTHS = [160, 320, 640, 1280]

/** The files by path: `{mime, bytes}`. */
export const files = Object.fromEntries(
  readdirSync(dir)
    .sort()
    .map((name) => [name, { mime: MIME[extname(name)], bytes: readFileSync(join(dir, name)) }]),
)

/** The checkout that plays, once for each screen it can begin at: the same page, its first line another. */
const { bytes: checkout } = files['checkout.html']
delete files['checkout.html']
for (const step of ['cart', 'addr', 'pay', 'done']) {
  const page = checkout.toString('utf8').replace('data-step="cart"', `data-step="${step}"`)
  files[`${step}.html`] = { mime: 'text/html', bytes: Buffer.from(page) }
}
// The two bigger screens are the address.
for (const name of ['fold', 'wide']) files[`${name}.html`] = files['addr.html']

/** Paths the function throws at. */
export const errors = {
  'missing.webp': { code: 'not_found', message: 'There is no missing.webp' },
  'missing.html': { code: 'not_found', message: 'There is no missing.html' },
}
/** Paths with one answer, whatever part is asked. */
export const fixed = {
  'too-big.webp': { data: 'UklGRg==', size: 9_000_000, mime: 'image/webp' },
  'torn.webp': { data: 'bm90IGEgcGFydA', size: 'some', mime: 'image/webp' },
}
/** Paths that never answer: what a picture on its way looks like. */
export const never = ['never.webp', 'never.html']

/** What the other functions answer. */
export const answers = { [FN.draw]: null }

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
export const calls = { ...answers, [FN.file]: file }
