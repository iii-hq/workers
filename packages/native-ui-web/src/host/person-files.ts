/**
 * The person's own files in a browser (catalogue 11: catalog.json › media.files and media.pieces): those they choose with
 * the browser's dialog, and those they paste into a MessageField or drop on it (catalogue 13). Each stays here as the
 * browser's `File`; the script gets its name, its type, its size and a small picture, and its pieces go to the caller's
 * fakes. The rules are the SDK's own.
 */

import {
  type Asked,
  begins,
  choose,
  fill,
  fits,
  goesOn,
  isObject,
  mimeOf,
  nameOf,
  pieceLength,
  piecesIn,
  valuesOf,
} from '@iii-dev/native-ui/files'
import { catalog, type Json, type JsonObject } from './catalog'
import { FileError } from './files'

const { filePreviewPx, maxFilePreviewBytes } = catalog.limits
/** How long a piece may take, and how many files go at a time. */
const PIECE_MS = 60_000
const AT_A_TIME = 2

/** What the script is told of a file. */
export interface ToldFile {
  id: number
  name: string
  mime: string
  size: number
  width?: number
  height?: number
  preview?: string
}
export interface CameIn {
  files: ToldFile[]
  refused: { name: string; why: string }[]
}
interface Kept {
  told: ToldFile
  file: File
  /** Its request goes on: ends it, for a file that is dropped. */
  cancel: (() => void) | null
}

/** Endings for a file without a name, where the browser says a type alone (a pasted picture). */
const ENDINGS: Record<string, string> = { 'image/png': 'png', 'image/gif': 'gif', 'image/webp': 'webp' }

/** The device's own time, as `nameOf` takes it. */
function moment(at: number): string {
  const d = new Date(at)
  return new Date(at - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 19)
}

/** Whether its bytes can be read: a folder that is dropped comes as a file too. */
async function opens(file: File): Promise<boolean> {
  try {
    await file.slice(0, 1).arrayBuffer()
    return true
  } catch {
    return false
  }
}

/** A picture's size and, when it is asked for, its small one; nothing of what the browser can't read. */
async function pictureOf(file: File, preview: boolean): Promise<Pick<ToldFile, 'width' | 'height' | 'preview'>> {
  if (typeof createImageBitmap !== 'function') return {}
  let picture: ImageBitmap
  try {
    picture = await createImageBitmap(file)
  } catch {
    return {}
  }
  const { width, height } = picture
  try {
    if (!preview) return { width, height }
    const least = Math.min(1, filePreviewPx / Math.max(width, height))
    for (let scale = least; scale > least / 8; scale /= 1.5) {
      const canvas = document.createElement('canvas')
      canvas.width = Math.max(1, Math.round(width * scale))
      canvas.height = Math.max(1, Math.round(height * scale))
      canvas.getContext('2d')?.drawImage(picture, 0, 0, canvas.width, canvas.height)
      // A PNG keeps what is see-through; most photos are too large for one and have nothing of it.
      for (const uri of [
        file.type === 'image/jpeg' ? '' : canvas.toDataURL('image/png'),
        canvas.toDataURL('image/jpeg', 0.8),
      ]) {
        const data = /^data:image\/(?:png|jpeg);base64,(.+)$/.exec(uri)?.[1]
        if (data && (data.length * 3) / 4 <= maxFilePreviewBytes) return { width, height, preview: uri }
      }
    }
    return { width, height }
  } finally {
    picture.close()
  }
}

function base64(bytes: Uint8Array): string {
  let text = ''
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(text)
}

export class PersonFiles {
  private readonly kept = new Map<number, Kept>()
  private lastId = 0
  private going = 0
  private readonly line: (() => void)[] = []

  /** `call`: the caller's fake of a function of the worker, which refuses what the app may not call. */
  constructor(private readonly call: (fn: string, args: Json) => Promise<unknown>) {}

  /** Files that came, held to what was asked: what the script is told, or null when the app would keep too many. */
  async take(asked: Asked & { preview?: boolean }, files: readonly File[]): Promise<CameIn | null> {
    const at = moment(Date.now())
    const names: string[] = []
    const named = files.map((file) => {
      const mime = mimeOf(file.type)
      const name = nameOf(file.name, mime, at, ENDINGS[mime], names)
      names.push(name)
      return { name, mime, size: file.size, file }
    })
    const seen = await Promise.all(named.map(async (f) => ({ ...f, unreadable: !(await opens(f.file)) })))
    const all = [...this.kept.values()]
    const answer = choose(asked, seen, { files: all.length, bytes: all.reduce((sum, k) => sum + k.told.size, 0) })
    if (!answer) return null
    const pictures = await Promise.all(
      answer.files.map(({ file, mime }) =>
        fits(['image/*'], { name: '', mime }) ? pictureOf(file, asked.preview === true) : {},
      ),
    )
    const told = answer.files.map(({ name, mime, size, file }, i) => {
      const one: ToldFile = { id: ++this.lastId, name, mime, size, ...pictures[i] }
      this.kept.set(one.id, { told: one, file, cancel: null })
      return one
    })
    return { files: told, refused: answer.refused }
  }

  /** Those of a paste or a drop (field.files): with too many kept none is taken, and each is refused for it. */
  async come(asked: Asked & { preview?: boolean }, files: readonly File[]): Promise<CameIn> {
    const answer = await this.take({ ...asked, max: asked.max ?? catalog.limits.maxFilesPicked }, files)
    if (answer) return answer
    const at = moment(Date.now())
    return { files: [], refused: files.map((f) => ({ name: nameOf(f.name, mimeOf(f.type), at), why: 'too_many' })) }
  }

  /** `filesSend`: its pieces go one after the other from `offset`, for about a second (media.pieces). */
  async send({ id, to, offset }: JsonObject): Promise<Json> {
    if (!isObject(to) || typeof to.fn !== 'string' || !isObject(to.args ?? {})) {
      throw new FileError('invalid', 'to is {fn, args}')
    }
    const { fn } = to
    const args = to.args ?? {}
    if (piecesIn(args) > 1) throw new FileError('invalid', '$data stands once in args')
    const kept = this.kept.get(id as number)
    if (!kept) throw new FileError('invalid', `there is no file ${id}: it was sent, or dropped`)
    if (kept.cancel) throw new FileError('busy', `file ${id} is being sent`)
    if (!begins(kept.told.size, offset)) {
      throw new FileError('invalid', `no piece of file ${id} begins at ${offset}`)
    }
    const dropped = new Promise<never>((_, fail) => {
      kept.cancel = () => fail(new FileError('cancelled', `file ${id} was dropped`))
    })
    try {
      return await Promise.race([this.pieces(kept, fn, args, offset as number), dropped])
    } finally {
      kept.cancel = null
    }
  }

  private async pieces(kept: Kept, fn: string, args: unknown, offset: number): Promise<Json> {
    const { told, file } = kept
    const came = Date.now()
    await this.turn()
    try {
      let at = offset
      do {
        const length = pieceLength(told.size, at)
        let bytes: Uint8Array
        try {
          bytes = new Uint8Array(await file.slice(at, at + length).arrayBuffer())
        } catch {
          throw new FileError('unreadable', `file ${told.id} changed since it was chosen, or is gone`)
        }
        const answer = await this.inTime(this.call(fn, fill(args, valuesOf(told, at, base64(bytes)))))
        at += length
        if (at < told.size) continue
        this.kept.delete(told.id)
        return { sent: at, answer: (answer ?? null) as Json }
      } while (this.kept.has(told.id) && goesOn(Date.now() - came))
      return { sent: at }
    } finally {
      this.going--
      this.line.shift()?.()
    }
  }

  private async turn(): Promise<void> {
    if (this.going >= AT_A_TIME) await new Promise<void>((next) => this.line.push(next))
    this.going++
  }

  private async inTime(call: Promise<unknown>): Promise<unknown> {
    let timer: ReturnType<typeof setTimeout> | undefined
    const late = new Promise<never>((_, fail) => {
      timer = setTimeout(() => fail(new FileError('timeout', "The engine didn't answer in time")), PIECE_MS)
    })
    try {
      return await Promise.race([call, late])
    } finally {
      clearTimeout(timer)
    }
  }

  /** `filesDrop`, and the end of the script for all of them. */
  drop(id: number): void {
    this.kept.get(id)?.cancel?.()
    this.kept.delete(id)
  }

  clear(): void {
    for (const id of [...this.kept.keys()]) this.drop(id)
  }
}

/** The browser's own dialog. Resolves with what was chosen, nothing when it was closed. */
export function openDialog({ accept, max }: Asked): Promise<File[]> {
  if (typeof document === 'undefined') throw new FileError('unsupported', 'there is no page to choose from')
  const input = document.createElement('input')
  input.type = 'file'
  input.multiple = (max ?? 1) > 1
  if (accept?.length) input.accept = accept.join(',')
  return new Promise((done) => {
    const end = () => {
      input.remove()
      done([...(input.files ?? [])])
    }
    input.addEventListener('change', end)
    input.addEventListener('cancel', end)
    // In the page, or a browser may forget it while the dialog is open.
    input.style.display = 'none'
    document.body.append(input)
    input.click()
  })
}
