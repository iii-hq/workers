/**
 * The files of a message that is being written. Each goes to the worker as soon as it was chosen, and the message names
 * it by the id that it has there. The app sends them: nothing of what is in them comes here.
 */
import { createSignal, drawsCatalog, iii, type PickedFile, type RefusedFile } from '@iii-dev/native-ui'
import type { Message, ThingItem } from './api'
import { act, call, isError, say } from './api'
import { size } from './rows'
import { status } from './state'
import { newId } from './uuid'

/** As the worker has it, too. */
export const MOST = 10

export interface Attached extends Pick<PickedFile, 'id' | 'name' | 'mime' | 'size' | 'preview'> {
  /** How much of it is there, 0 to 1. */
  part: number
  /** What the message names it by, once all of it is there. */
  file: string | null
  error: string | null
}

const [all, setAll] = createSignal<ReadonlyMap<string, readonly Attached[]>>(new Map())
const picked = new Map<number, PickedFile>()
/** Each ends with what the worker has it by, and with nothing when it could not go. */
const going = new Map<number, Promise<string | undefined>>()

/** By the field: the thread or the conversation. */
export const filesIn = (key: string) => all().get(key) ?? []
const put = (key: string, files: readonly Attached[]) => setAll((was) => new Map(was).set(key, files))
const change = (key: string, id: number, to: Partial<Attached>) =>
  put(
    key,
    filesIn(key).map((f) => (f.id === id ? { ...f, ...to } : f)),
  )

/** An older app has no way to choose one. */
export const canAttach = () => drawsCatalog(11)

const WHY = {
  too_many: `A message has at most ${MOST} files.`,
  type: 'It can not be sent.',
  too_big: '',
  unreadable: 'It can not be read. A folder can not be sent.',
}

/** How many more a message takes, and how large each. */
export const takes = (key: string) => ({
  max: MOST - filesIn(key).length,
  maxBytes: status()?.max_file_bytes,
  preview: true,
})

export const attach = (key: string, conversation: string) =>
  act(async () => {
    if (takes(key).max < 1) throw new Error(WHY.too_many)
    const { files, refused } = await iii.files.pick(takes(key))
    take(key, conversation, files, refused)
  })

/** Those that were chosen, or pasted into the field, or dropped on it. */
export function take(key: string, conversation: string, all: readonly PickedFile[], refused: readonly RefusedFile[]) {
  const [no] = refused
  const { max, maxBytes } = takes(key)
  // One that was dropped while another was on its way in may be one too many.
  const files = all.slice(0, max)
  for (const file of all.slice(max)) file.drop()
  const why = no ? no.why : files.length < all.length ? 'too_many' : null
  if (why) {
    const more = refused.length > 1 ? ` ${refused.length - 1} more could not be taken.` : ''
    const words = why === 'too_big' ? `It is larger than ${size(maxBytes ?? 0)}.` : WHY[why]
    iii.ui.toast(why === 'too_many' ? words : `${no?.name}: ${words}${more}`, 'error')
  }
  for (const file of files) picked.set(file.id, file)
  put(key, [
    ...filesIn(key),
    ...files.map(({ id, name, mime, size, preview }) => ({
      id,
      name,
      mime,
      size,
      preview,
      part: 0,
      file: null,
      error: size === 0 ? 'This is empty' : null,
    })),
  ])
  for (const file of files) if (file.size > 0) send(key, conversation, file)
}

function send(key: string, conversation: string, file: PickedFile) {
  const { id } = file
  const args = {
    conversation,
    upload: newId(),
    name: '$name',
    mime: '$mime',
    width: '$width',
    height: '$height',
    data: '$data',
    offset: '$offset',
    more: '$more',
  }
  const go = async () => {
    try {
      const to = { fn: 'chat-client::file::add', args }
      const added = await file.sendTo<{ file: { id: string } }>(to, { onProgress: (part) => change(key, id, { part }) })
      picked.delete(id)
      change(key, id, { file: added.file.id })
      return added.file.id
    } catch (error) {
      if (!isError(error, 'cancelled')) change(key, id, { error: say(error) })
    }
  }
  going.set(id, go())
}

let stored = 0
/** An object of Storage: the worker makes it a file of this conversation by itself. */
export function attachStored(key: string, conversation: string, item: ThingItem) {
  if (filesIn(key).length >= MOST) {
    iii.ui.toast(WHY.too_many, 'error')
    return
  }
  // The app counts its own from 1 up.
  stored -= 1
  const id = stored
  put(key, [...filesIn(key), { id, name: item.title, mime: '', size: 0, part: 0, file: null, error: null }])
  const go = async () => {
    try {
      const {
        id: file,
        name,
        mime,
        size,
      } = await call<Message['files'][number]>('thing::file', { conversation, id: item.id }, 120_000)
      change(key, id, { file, name, mime, size })
      return file
    } catch (error) {
      change(key, id, { error: say(error) })
    }
  }
  going.set(id, go())
}

/** Takes one out of the message, and from the worker, which has it already or soon. */
export function takeOut(key: string, id: number) {
  void going
    .get(id)
    ?.then((file) => file && call('file::drop', { id: file }))
    .catch(() => {})
  put(
    key,
    filesIn(key).filter((f) => f.id !== id),
  )
  drop(id)
}

function drop(id: number) {
  picked.get(id)?.drop()
  picked.delete(id)
  going.delete(id)
}

/** Once none of them is on its way any more: whether all are there. */
export async function allThere(key: string): Promise<boolean> {
  for (;;) {
    const waits = filesIn(key).filter((f) => !f.file && !f.error)
    if (waits.length === 0) return filesIn(key).every((f) => f.file)
    await Promise.all(waits.map((f) => going.get(f.id)))
  }
}

/** They go with a message: the field is empty again. `back` puts them there once more when it could not go. */
export function takeFiles(key: string): { files: string[]; back: () => void } {
  const files = filesIn(key)
  put(key, [])
  return {
    files: files.flatMap((f) => f.file ?? []),
    back: () => {
      // The message may have gone all the same: its files stay with the worker, whatever becomes of them here.
      for (const f of files) going.delete(f.id)
      put(key, [...files, ...filesIn(key)])
    },
  }
}

/** Another team, or none. */
export function forgetFiles() {
  for (const files of all().values()) for (const f of files) drop(f.id)
  setAll(new Map())
}
