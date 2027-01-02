/**
 * The rules for the person's own files (catalog.json › media.files and
 * media.pieces) in plain JS: what a file is called and of what type it is
 * for the script, which files are taken, and the pieces they go in.
 * vectors/files.json is made with them, and the test host and the browser's
 * host run them as they are.
 */

/** Of `limits`, by the same names. */
export const fileChunkBytes = 768 * 1024
export const maxFileBytes = 100 * 1024 ** 2
export const maxFilesPicked = 20
export const maxFilesKept = 40
export const maxFilesKeptBytes = 1024 ** 3

const UNKNOWN = 'application/octet-stream'
const MAX_NAME = 255
/** How many refused files the script is told of. */
const MAX_REFUSED = 100
/** How long a request goes on. */
const TURN_MS = 1_000

export const isObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v)

const PART = '[a-z0-9!#$&^_.+-]+'
/** A type, a kind or an ending. */
const ENTRY = new RegExp(String.raw`^(?:${PART}/(?:${PART}|\*)|\.${PART})$`, 'i')
/** Capital letters count as small ones: A to Z, no other, whatever the language. */
export const small = (text) => text.replace(/[A-Z]+/g, (letters) => letters.toLowerCase())

/** What is wrong with an `accept`, or null. */
export function badAccept(accept) {
  if (accept === undefined || accept === null) return null
  if (!Array.isArray(accept) || accept.length > 50) return 'accept is a list of at most 50 types, kinds and endings'
  const bad = accept.find((entry) => typeof entry !== 'string' || entry.length > 100 || !ENTRY.test(entry))
  return bad === undefined ? null : `accept: ${JSON.stringify(bad)} is no type, kind (image/*) nor ending (.pdf)`
}

/** Whether a file of this name and type may be chosen. */
export function fits(accept, { name, mime }) {
  if (!accept?.length) return true
  return accept.map(small).some((entry) => {
    if (entry.startsWith('.')) return small(name).endsWith(entry)
    return entry.endsWith('/*') ? mime.startsWith(entry.slice(0, -1)) : mime === entry
  })
}

/** The type the script is told: `said` by the system, `byEnding` what it has for the name's ending. */
export function mimeOf(said, byEnding) {
  const plain = (type) => small((type ?? '').split(';')[0].trim())
  return [said, byEnding].map(plain).find((type) => type.includes('/') && type !== UNKNOWN) ?? UNKNOWN
}

/** What a type ends in, where systems don't say the same. */
const ENDINGS = { 'image/jpeg': 'jpg', 'video/quicktime': 'mov', [UNKNOWN]: null }

/**
 * The name the script is told. `given`: as the system says it; `at`: when it was chosen, `2026-12-30T14:05:09` in the
 * device's time; `ending`: what the system has for the type, for a file without a name; `before`: the names of those
 * chosen before it.
 */
export function nameOf(given, mime, at, ending = null, before = []) {
  const name = (given ?? '').replace(/\p{Cc}/gu, '').replace(/^.*[/\\]/s, '')
  if (/^\p{White_Space}*$/u.test(name) || name === '.' || name === '..') {
    const kind = { image: 'Photo', video: 'Video' }[mime.split('/')[0]] ?? 'File'
    const [day, time] = at.split('T')
    const last = Object.hasOwn(ENDINGS, mime) ? ENDINGS[mime] : ending
    const called = (n) =>
      `${kind} ${day} at ${time.replaceAll(':', '.')}${n > 1 ? ` (${n})` : ''}${last ? `.${last}` : ''}`
    let n = 1
    while (before.includes(called(n))) n++
    return called(n)
  }
  const letters = [...name]
  if (letters.length <= MAX_NAME) return name
  const kept = [...(/(?<=.)\.[^.\p{White_Space}]{1,15}$/su.exec(name)?.[0] ?? '')]
  return [...letters.slice(0, MAX_NAME - kept.length), ...kept].join('')
}

/** A whole number inside `min` to `max`, or `missing`. */
const within = (v, min, max, missing) => (Number.isInteger(v) ? Math.min(max, Math.max(min, v)) : missing)

/**
 * What a pick says of the files that were chosen, `[{name, mime, size, unreadable?}]` as the script is told of them:
 * `{files, refused}`, or null when the worker would have too many with those it has (`kept`, `{files, bytes}`).
 */
export function choose({ accept, max, maxBytes }, chosen, kept = { files: 0, bytes: 0 }) {
  const many = within(max, 1, maxFilesPicked, 1)
  const large = within(maxBytes, 1, maxFileBytes, maxFileBytes)
  const files = []
  const refused = []
  for (const [i, file] of chosen.entries()) {
    let why = null
    if (i >= many) why = 'too_many'
    else if (!fits(accept, file)) why = 'type'
    else if (file.size > large) why = 'too_big'
    else if (file.unreadable) why = 'unreadable'
    if (why === null) files.push(file)
    else if (refused.length < MAX_REFUSED) refused.push({ name: file.name, why })
  }
  const bytes = files.reduce((sum, file) => sum + file.size, kept.bytes)
  return kept.files + files.length > maxFilesKept || bytes > maxFilesKeptBytes ? null : { files, refused }
}

/**
 * The args of a call: a string equal to one of `values` becomes its value, at any depth. One whose value is undefined
 * drops its key, and is null in a list.
 */
export function fill(template, values) {
  const marked = (v) => typeof v === 'string' && Object.hasOwn(values, v)
  if (marked(template)) return values[template] ?? null
  if (Array.isArray(template)) return template.map((v) => fill(v, values))
  if (!isObject(template)) return template
  const there = Object.entries(template).filter(([, v]) => !marked(v) || values[v] !== undefined)
  return Object.fromEntries(there.map(([k, v]) => [k, fill(v, values)]))
}

/** How often `$data` stands in the args of a file: more than once is invalid. */
export function piecesIn(args) {
  if (args === '$data') return 1
  if (args === null || typeof args !== 'object') return 0
  return Object.values(args).reduce((sum, v) => sum + piecesIn(v), 0)
}

/** Whether a piece can begin at `offset`. */
export const begins = (size, offset) => Number.isInteger(offset) && offset >= 0 && (offset < size || offset === 0)

/** How long the piece at `offset` is. */
export const pieceLength = (size, offset) => Math.min(fileChunkBytes, size - offset)

/** What a piece puts in the places of `to.args`. */
export function valuesOf({ name, mime, size, width, height }, offset, data) {
  const last = offset + pieceLength(size, offset) >= size
  return {
    ...{ $data: data, $offset: offset, $more: !last, $last: last },
    ...{ $name: name, $mime: mime, $size: size, $width: width, $height: height },
  }
}

/** Whether a request goes on with another piece, `waited` ms after it came. */
export const goesOn = (waited) => waited < TURN_MS
