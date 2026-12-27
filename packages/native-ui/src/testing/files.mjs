/** Reads a file of the worker the way a host does (catalog.json › media.file), and checks each answer. */

import { Buffer } from 'node:buffer'
import { catalog } from './protocol.mjs'

const { maxHtmlChars } = catalog.limits

const PICTURE = { maxBytes: catalog.limits.maxPictureBytes, mimes: ['image/png', 'image/jpeg', 'image/webp'] }
/**
 * What each type shows (its own docs): the most bytes it takes and the types it draws. A character is 3 bytes at most
 * (4 count as two characters). In small letters, what has no type of its own (catalogue 7): the picture of a board, a
 * Compare, a cover or the clipboard, and the clipboard's text.
 */
const SHOWN = {
  Image: { ...PICTURE, mimes: [...PICTURE.mimes, 'image/gif'] },
  Video: { maxBytes: catalog.limits.maxFileBytes, mimes: ['video/mp4', 'video/webm'] },
  HtmlView: { maxBytes: 3 * maxHtmlChars, maxChars: maxHtmlChars, mimes: ['text/html'] },
  picture: PICTURE,
  text: { maxBytes: 3 * maxHtmlChars, maxChars: maxHtmlChars, utf8: true },
}

/** What the reader finds wrong, with the code a host gives it (media.failure). */
function wrongFile(code, message) {
  return Object.assign(new Error(`readFile: ${message}`), { code })
}

/**
 * The whole file `call` answers for, part by part. `call(payload)` is the
 * worker's function; `type` the node's that shows it, when one does. Throws
 * at the first answer a host could not use: this reader forgives nothing,
 * not even the one failure per part that a host does.
 */
export async function readWholeFile(file, call, { type, chunkBytes = catalog.limits.fileChunkBytes } = {}) {
  const { maxBytes, maxChars, mimes, utf8 } = SHOWN[type] ?? { maxBytes: catalog.limits.maxFileBytes, mimes: null }
  const { payload = {}, key } = file
  if (payload === null || typeof payload !== 'object' || Array.isArray(payload)) {
    throw wrongFile('invalid', `the payload of ${file.fn} is ${JSON.stringify(payload)}, not an object`)
  }
  if (key !== undefined && typeof key !== 'string') {
    throw wrongFile('invalid', `the key of ${file.fn} is ${JSON.stringify(key)}, not a string`)
  }
  let size = null
  let mime = null
  let calls = 0

  const ask = async (offset, length) => {
    const where = `${file.fn} at offset ${offset}, length ${length}`
    const wrong = (what, code = 'bad_answer') => wrongFile(code, `${where}: ${what}`)
    calls++
    const answer = await call({ ...payload, offset, length })
    if (answer === null || typeof answer !== 'object' || Array.isArray(answer)) {
      throw wrong(`answered ${JSON.stringify(answer)?.slice(0, 80)}, not {data, size, mime}`)
    }
    if (typeof answer.data !== 'string') throw wrong('data is not a string')
    const bytes = Buffer.from(answer.data, 'base64')
    if (bytes.toString('base64') !== answer.data) throw wrong('data is not base64 (the standard alphabet, padded)')
    if (!Number.isInteger(answer.size) || answer.size < 0) throw wrong(`size is ${JSON.stringify(answer.size)}`)
    if (typeof answer.mime !== 'string' || !/^[\w.+-]+\/[\w.+-]+/.test(answer.mime)) {
      throw wrong(`mime is ${JSON.stringify(answer.mime)}, not a type like image/png`)
    }
    if (size !== null && answer.size !== size) throw wrong(`size is ${answer.size}, and was ${size}`)
    size = answer.size
    mime ??= answer.mime
    if (size > maxBytes) throw wrong(`too_big: ${size} bytes, and ${type ?? 'a file'} takes ${maxBytes}`, 'too_big')
    if (mimes && !mimes.includes(mime.split(';')[0].trim().toLowerCase())) {
      throw wrong(`unsupported: ${type} does not show ${mime}`, 'unsupported')
    }
    if (bytes.length > length) throw wrong(`answered ${bytes.length} bytes, more than asked`)
    if (offset + bytes.length > size) throw wrong(`answered ${bytes.length} bytes, past the end (size ${size})`)
    if (!bytes.length && offset < size) throw wrong(`answered no bytes, before the end (size ${size})`)
    return bytes
  }

  const first = await ask(0, chunkBytes)
  const whole = Buffer.alloc(size)
  first.copy(whole)
  /** Fills `from` to `to`: an answer may be shorter than asked. */
  const fill = async (from, to) => {
    for (let at = from; at < to; ) {
      const bytes = await ask(at, Math.min(chunkBytes, to - at))
      bytes.copy(whole, at)
      at += bytes.length
    }
  }
  // The end first: a player jumps to it, and a function that only goes on from where it stopped shows here.
  const parts = []
  for (let at = first.length; at < size; at += chunkBytes) parts.push([at, Math.min(size, at + chunkBytes)])
  for (const [from, to] of parts.reverse()) await fill(from, to)

  if (maxChars) {
    const { length } = read(whole, file, utf8)
    if (length > maxChars) {
      throw wrongFile('too_big', `too_big: ${length} characters, and ${type} takes ${maxChars}`)
    }
  }

  // A place no base64 group begins at, across what was read: the same bytes.
  if (size > 1) {
    const at = Math.min(size - 1, Math.max(1, first.length - 2))
    const again = await ask(at, Math.min(chunkBytes, 7))
    if (!again.equals(whole.subarray(at, at + again.length))) {
      throw wrongFile('bad_answer', `${file.fn} answers other bytes at offset ${at} than it did before`)
    }
  }
  return { bytes: new Uint8Array(whole), size, mime, calls }
}

/** The characters of `bytes`; with `strict`, `unsupported` when they aren't UTF-8. */
function read(bytes, file, strict) {
  try {
    return new TextDecoder('utf-8', { fatal: strict === true }).decode(bytes)
  } catch {
    throw wrongFile('unsupported', `unsupported: ${file.fn} answers bytes that are no UTF-8 text`)
  }
}
