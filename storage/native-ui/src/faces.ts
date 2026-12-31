/**
 * The faces that are read from the files themselves, four at a time. The host doesn't tell a script which pieces are on
 * screen, so it reads those of the first ones it is asked for and no other: the rest keep their title face.
 */
import { createSignal } from '@iii-dev/native-ui'
import { type Stored, storage } from './api'
import { type Face, faceOf, READS } from './face'
import { kindOf } from './kinds'
import { textOf } from './text'

/** The pieces a page reads the faces of, from its first. */
export const MOST = 60
const AT_ONCE = 4

const idOf = (f: Stored) => `${f.bucket}/${f.key}/${f.etag}`
const [read, setRead] = createSignal<ReadonlyMap<string, Face>>(new Map())
const asked = new Set<string>()
const queue: Stored[] = []
let busy = 0
let waiting: [string, Face][] = []

export const faceRead = (f: Stored) => read().get(idOf(f))

async function next(): Promise<void> {
  const f = queue.shift()
  if (!f) return
  busy++
  const kind = kindOf(f.key, f.content_type)
  const most = READS[kind] ?? 0
  const from = kind === 'log' ? Math.max(0, f.size - most) : 0
  try {
    const part = await storage.read(f.bucket, f.key, from, Math.min(most, f.size - from))
    waiting.push([idOf(f), faceOf(f.key, f.content_type, textOf(part.data), from === 0)])
  } catch {
    // It keeps its title face, which says nothing that isn't so.
  }
  busy--
  void next()
  // The wall is made again for what came in together, never for each.
  if (waiting.length >= 12 || (!busy && !queue.length && waiting.length)) {
    setRead(new Map([...read(), ...waiting]))
    waiting = []
  }
}

/** Reads the faces of these files that weren't asked for yet, in their order. */
export function wantFaces(files: readonly Stored[]): void {
  for (const f of files.slice(0, MOST)) {
    if (!READS[kindOf(f.key, f.content_type)] || !f.size || asked.has(idOf(f))) continue
    asked.add(idOf(f))
    queue.push(f)
  }
  while (busy < AT_ONCE && queue.length) void next()
}
