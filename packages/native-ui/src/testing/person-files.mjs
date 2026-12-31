/**
 * The person's own files in the test host (catalog.json › media.files and
 * media.pieces): the rules themselves, which vectors/files.json is made
 * with, and what the host keeps of the files the test says were chosen,
 * whose pieces go to the functions of `calls`.
 */

import { Buffer } from 'node:buffer'
import { catalog } from './protocol.mjs'

const { fileChunkBytes, maxFileBytes, maxFilePreviewBytes, maxFilesKept, maxFilesKeptBytes, maxFilesPicked } =
  catalog.limits

const UNKNOWN = 'application/octet-stream'
const MAX_NAME = 255
/** How many refused files the script is told of. */
const MAX_REFUSED = 100
/** How long a request goes on, how long a piece may take, and how many files of a worker go at a time. */
const TURN_MS = 1_000
const PIECE_MS = 60_000
const AT_A_TIME = 2

const isObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v)

// ── The rules ───────────────────────────────────────────────────────────────

const PART = '[a-z0-9!#$&^_.+-]+'
/** A type, a kind or an ending. */
const ENTRY = new RegExp(String.raw`^(?:${PART}/(?:${PART}|\*)|\.${PART})$`, 'i')
/** Capital letters count as small ones: A to Z, no other, whatever the language. */
const small = (text) => text.replace(/[A-Z]+/g, (letters) => letters.toLowerCase())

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

// ── The host ────────────────────────────────────────────────────────────────

/** What this system has for an ending. */
const TYPES = {
  ...{ jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', gif: 'image/gif', webp: 'image/webp' },
  ...{ svg: 'image/svg+xml', mp4: 'video/mp4', mov: 'video/quicktime', webm: 'video/webm', mp3: 'audio/mpeg' },
  ...{ txt: 'text/plain', md: 'text/markdown', csv: 'text/csv', html: 'text/html' },
  ...{ pdf: 'application/pdf', json: 'application/json', zip: 'application/zip' },
}
const endingOf = (mime) => Object.keys(TYPES).find((ending) => TYPES[ending] === mime)

const failure = (code, message) => Object.assign(new Error(message), { code })

/** The device's own time, as `nameOf` takes it. */
function moment(clock, timeZone) {
  const written = new Date(clock).toLocaleString('sv-SE', { timeZone })
  return written.replace(' ', 'T')
}

/** What the test says of a file, checked: a mistake there is the test's, and stops it. */
function given(file) {
  const { bytes, size, preview } = file
  if ((bytes === undefined) === (size === undefined) && !file.unreadable) {
    throw new Error('files.next: a file has bytes, or a size in their place')
  }
  if (preview !== undefined) {
    const [, data] = /^data:image\/(?:jpeg|png);base64,([\w+/]+=*)$/.exec(preview) ?? []
    if (!data || Buffer.from(data, 'base64').length > maxFilePreviewBytes) {
      throw new Error(`files.next: a preview is a data: URI of a JPEG or a PNG of at most ${maxFilePreviewBytes} bytes`)
    }
  }
  const content = bytes === undefined ? null : Buffer.from(bytes)
  return { ...file, content, size: content?.length ?? size ?? 0 }
}

export class PersonFiles {
  #host
  /** What the next picks choose. */
  #next = []
  /** The pick that is open: `{reqId, args}`, its reqId null once its page went. */
  #open = null
  /** The files the app keeps: id → `{told, content, changed, request}`. */
  #kept = new Map()
  #lastId = 0
  /** The files whose request waits for its turn, and how many are being sent. */
  #line = []
  #going = 0
  #failures = []
  /** What waits for the fake clock: `{at, ring}`. */
  #alarms = new Set()

  /** @param host the TestHost: its clock, its `calls` and its answers. */
  constructor(host) {
    this.#host = host
    /** How long each piece takes, on the fake clock. */
    this.pace = 0
  }

  get open() {
    return this.#open !== null
  }

  get kept() {
    return [...this.#kept.values()].map(({ told, sent }) => ({ ...told, sent }))
  }

  next(files) {
    this.#next.push(Array.isArray(files) ? files.map(given) : files)
  }

  fail(code, { offset, times = 1, arrives = false } = {}) {
    this.#failures.push({ code, offset, times, arrives })
  }

  change(id) {
    const file = this.#kept.get(id)
    if (!file) throw new Error(`files.change: the app keeps no file ${id}`)
    file.changed = true
  }

  /** `filesPick`, once the host let it open. */
  _pick(reqId, args) {
    const open = { reqId, args }
    this.#open = open
    const choice = this.#next.shift() ?? []
    this.#host._track(
      Promise.resolve(choice).then(
        (files) => {
          this.#open = null
          // Its page went meanwhile: what is chosen now is forgotten.
          if (open.reqId !== null) this.#chosen(reqId, args, files === choice ? files : files.map(given))
        },
        (err) => {
          this.#open = null
          throw err
        },
      ),
    )
  }

  /** The page that asked went, and the sheet with it: nothing was chosen. A system's picker stays open. */
  _left() {
    if (!this.#open || this.#open.reqId === null) return
    this.#host._respond(this.#open.reqId, true, { files: [], refused: [] })
    this.#open.reqId = null
  }

  /** The script ended: its files are forgotten, no other piece goes, and a choice that is still open is for nobody. */
  _end() {
    if (this.#open) this.#open.reqId = null
    for (const file of this.#kept.values()) this.#answer(file, () => {})
    this.#kept.clear()
    this.#next = []
    this.#alarms.clear()
  }

  #chosen(reqId, args, files) {
    const answer = this.#taken(args, files)
    if (answer) return this.#host._respond(reqId, true, answer)
    this.#host._error(reqId, 'quota', 'the app keeps too many files of this worker: send or drop them')
  }

  /** Files that came into a MessageField (field.files): with too many kept none is taken, and each is refused for it. */
  _come(args, files) {
    const all = files.map(given)
    const answer = this.#taken(args, all)
    if (answer) return answer
    return { files: [], refused: this.#named(all).map(({ name }) => ({ name, why: 'too_many' })) }
  }

  /** The files as the script is told of them, each with its name and its type. */
  #named(files) {
    const host = this.#host
    const at = moment(host.clock, host.envState.timeZone)
    const names = []
    return files.map((file) => {
      const mime = mimeOf(file.mime, TYPES[/\.(\w+)$/.exec(small(file.name ?? ''))?.[1]])
      const name = nameOf(file.name, mime, at, endingOf(mime), names)
      names.push(name)
      return { ...file, mime, name }
    })
  }

  /** Those of `files` that `args` lets through are kept: what the script is told, or null when they are too many. */
  #taken(args, files) {
    const all = [...this.#kept.values()]
    const kept = { files: all.length, bytes: all.reduce((sum, { told }) => sum + told.size, 0) }
    const answer = choose(args, this.#named(files), kept)
    if (!answer) return null
    const told = answer.files.map(({ name, mime, size, width, height, preview, content }) => {
      const picture = mime.startsWith('image/') ? { width, height, ...(args.preview === true && { preview }) } : {}
      const there = Object.entries(picture).filter(([, v]) => v !== undefined)
      const file = { id: ++this.#lastId, name, mime, size, ...Object.fromEntries(there) }
      this.#kept.set(file.id, { told: file, content, sent: 0, changed: false, request: null })
      return file
    })
    return { files: told, refused: answer.refused }
  }

  _send(reqId, { id, to, offset }) {
    const host = this.#host
    const wrong = (code, message) => host._error(reqId, code, message)
    if (!isObject(to) || typeof to.fn !== 'string' || !isObject(to.args ?? {})) {
      return wrong('invalid', 'to is {fn, args}')
    }
    if (piecesIn(to.args) > 1) return wrong('invalid', '$data stands once in args')
    if (!host._allowed(to.fn)) return wrong('forbidden', `${host.ns} may only call ${host.ns}::… functions`)
    const file = this.#kept.get(id)
    if (!file) return wrong('invalid', `there is no file ${id}: it was sent, or dropped`)
    if (file.request) return wrong('busy', `file ${id} is being sent`)
    if (!begins(file.told.size, offset)) return wrong('invalid', `no piece of file ${id} begins at ${offset}`)
    const request = { reqId, to, offset, came: host.clock }
    request.over = new Promise((done) => {
      request.end = done
    })
    file.request = request
    this.#line.push(file)
    this.#start()
  }

  _drop(reqId, id) {
    const file = this.#kept.get(id)
    if (file) this.#answer(file, () => this.#host._error(file.request.reqId, 'cancelled', `file ${id} was dropped`))
    this.#kept.delete(id)
    this.#host._respond(reqId, true, null)
    this.#start()
  }

  /** When something happens next, on the fake clock. */
  _nextAlarm() {
    return Math.min(Number.POSITIVE_INFINITY, ...[...this.#alarms].map(({ at }) => at))
  }

  /** The clock got here. */
  _ring() {
    for (const alarm of [...this.#alarms]) if (alarm.at <= this.#host.clock) alarm.ring()
  }

  /** Ends the request of `file`, if it has one, with what `say` answers. */
  #answer(file, say) {
    if (!file.request) return
    say()
    file.request.end()
    file.request = null
    this.#line = this.#line.filter((f) => f !== file)
  }

  /** The files whose turn it is. */
  #start() {
    while (this.#going < AT_A_TIME && this.#line.length) {
      this.#going++
      const file = this.#line.shift()
      this.#host._track(
        this.#run(file, file.request).finally(() => {
          this.#going--
          this.#start()
        }),
      )
    }
  }

  async #run(file, request) {
    const host = this.#host
    const { id, size } = file.told
    let at = request.offset
    try {
      do {
        const answer = await this.#piece(file, request, at)
        // Dropped meanwhile: it was answered.
        if (file.request !== request) return
        at += pieceLength(size, at)
        file.sent = Math.max(file.sent, at)
        if (at < size) continue
        this.#kept.delete(id)
        return this.#answer(file, () => host._respond(request.reqId, true, { sent: at, answer: answer ?? null }))
      } while (goesOn(host.clock - request.came))
      this.#answer(file, () => host._respond(request.reqId, true, { sent: at }))
    } catch (err) {
      if (file.request !== request) return
      const code = typeof err?.code === 'string' ? err.code : 'invocation_failed'
      this.#answer(file, () => host._error(request.reqId, code, err?.message ?? String(err)))
    }
  }

  /** One piece: what the function answered to it. */
  async #piece(file, { to, over }, offset) {
    const host = this.#host
    if (file.changed) throw failure('unreadable', `file ${file.told.id} changed since it was chosen, or is gone`)
    const length = pieceLength(file.told.size, offset)
    const bytes = file.content?.subarray(offset, offset + length) ?? Buffer.alloc(length)
    const args = fill(to.args ?? {}, valuesOf(file.told, offset, bytes.toString('base64')))
    const fails = this.#failures.find((f) => f.times > 0 && (f.offset === undefined || f.offset === offset))
    if (fails) fails.times--
    const call = async () => {
      if (fails && !fails.arrives) throw failure(fails.code, `the piece at ${offset} failed`)
      const answer = await host._invoke(to.fn, structuredClone(args))
      if (fails) throw failure(fails.code, `the answer to the piece at ${offset} was lost`)
      return answer
    }
    const began = host.clock
    const paced = this.#at(began + this.pace)
    const late = this.#at(began + PIECE_MS)
    try {
      return await Promise.race([
        Promise.all([call(), paced.rings]).then(([answer]) => answer),
        late.rings.then(() => {
          throw failure('timeout', "The engine didn't answer in time")
        }),
        over,
      ])
    } finally {
      this.#alarms.delete(paced)
      this.#alarms.delete(late)
    }
  }

  /** `rings` resolves when the fake clock is at `at`. */
  #at(at) {
    const alarm = { at }
    alarm.rings = new Promise((done) => {
      alarm.ring = () => {
        this.#alarms.delete(alarm)
        done()
      }
    })
    if (at > this.#host.clock) this.#alarms.add(alarm)
    else alarm.ring()
    return alarm
  }
}
