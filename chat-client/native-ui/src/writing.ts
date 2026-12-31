/**
 * What the person writes, beside the conversations: their drafts, which are the same on all their machines, what goes
 * out later, and the emoji of the team. The worker has it. Only words that it does not have are kept on the device.
 */
import { createSignal } from '@iii-dev/native-ui'
import { DraftSync } from '../../ui/src/draft-sync'
import { oneAtATime } from '../../ui/src/reads'
import type { Command, DraftItem, Place, Scheduled, TeamEmoji } from './api'
import { call, hear, inside, touches } from './api'
import { drop, forgetKept, keep, leftOver } from './kept'
import { status } from './state'
import { place } from './when'

/** The drafts as the worker has them, the last ones first. */
export const [begun, setBegun] = createSignal<DraftItem[]>([])
export const [scheduled, setScheduled] = createSignal<Scheduled[]>([])
export const [emoji, setEmoji] = createSignal<TeamEmoji[]>([])

/* what stands in the fields, by thread or conversation */

const [texts, setTexts] = createSignal<ReadonlyMap<string, string>>(new Map())
export const textIn = (key: string) => texts().get(key) ?? ''
const put = (key: string, text: string) => setTexts((all) => new Map(all).set(key, text))

/** What another machine's words did not replace here is only here, as long as they are the worker's. */
function saved(key: string) {
  const at = begun().find((d) => keyOf(d) === key)
  if (at && drafts.isApart(key)) keep(at, textIn(key))
  else drop(key)
}

export const drafts: DraftSync = new DraftSync({ text: textIn, put, saved })
drafts.saves(async (draft) => {
  try {
    return await call<{ text: string }>('draft::set', draft)
  } catch (error) {
    keep(draft, draft.text)
    throw error
  }
})

/** The person wrote it here. */
export function write(key: string, text: string) {
  put(key, text)
  drafts.changed(key)
}

export const keyOf = (at: Pick<Place, 'conversation' | 'thread'>) => at.thread ?? at.conversation

/** Puts a text in a draft, or takes the draft away, on every machine and in the field here. */
export async function setDraft({ conversation, thread }: Place, text: string) {
  await call('draft::set', { conversation, ...(thread ? { thread } : {}), text })
  const key = keyOf({ conversation, thread })
  put(key, text)
  drafts.known(key, text)
}

/* what the worker has */

let turn = 0

/** Another team, or none: nothing of the one before stays. */
export function forgetWriting() {
  turn += 1
  drafts.forget()
  forgetKept()
  commands.clear()
  setTexts(new Map())
  setBegun([])
  setScheduled([])
  setEmoji([])
}

/** The chat goes on without it: when it cannot be read, what was there stays, and the next event asks again. */
const beside = <T>(name: string, payload: () => object, show: (found: T) => void) =>
  oneAtATime(async () => {
    if (!inside(status())) return
    const asked = turn
    try {
      const found = await call<T>(name, payload())
      if (asked === turn) show(found)
    } catch {
      // As said above.
    }
  })

let since = 0
const readDrafts = beside<{ drafts: DraftItem[] }>(
  'draft::list',
  () => {
    since = drafts.reading()
    return {}
  },
  (found) => {
    setBegun(found.drafts)
    drafts.take(found.drafts, since)
  },
)
const readScheduled = beside<{ scheduled: Scheduled[] }>('schedule::list', place, (found) =>
  setScheduled(found.scheduled),
)
const readEmoji = beside<{ emoji: TeamEmoji[] }>(
  'emoji::list',
  () => ({}),
  (found) => setEmoji(found.emoji),
)

/** Puts back what was here when the app was closed, and that the worker did not have. */
async function putBack() {
  const team = status()?.team?.id
  if (!team || !inside(status())) return
  for (const one of await leftOver(team)) {
    const key = keyOf({ conversation: one.conversation, thread: one.thread ?? null })
    const there = begun().find((d) => keyOf(d) === key)?.text ?? ''
    // Who is faster than this has begun something else.
    if (textIn(key) !== there) continue
    drafts.place(key, one.conversation, one.thread)
    // They went on elsewhere with these words.
    if (there.startsWith(one.text)) drop(key)
    else {
      put(key, one.text)
      // Another machine wrote other words: those stay in the worker until somebody goes on here.
      if (one.text.startsWith(there)) void drafts.save(key)
      else drafts.known(key, there, true)
    }
  }
}

/** Reads it all, and sends what was written while nobody took it. */
export async function readWriting() {
  await Promise.all([readDrafts(), readScheduled(), readEmoji()])
  drafts.saveAll()
  await putBack()
}

hear((event) => {
  if (event.type === 'emoji') void readEmoji()
  if (event.type !== 'personal') return
  if (touches(event.keys, 'draft:')) void readDrafts()
  if (touches(event.keys, 'later:')) void readScheduled()
})

/** What can be typed after a `/`, by conversation: asked for when somebody begins one. */
const commands = new Map<string, Command[]>()

export async function commandsOf(conversation: string): Promise<Command[]> {
  const known = commands.get(conversation)
  if (known) return known
  const asked = turn
  const found = await call<{ commands: Command[] }>('command::list', { conversation })
  if (asked === turn) commands.set(conversation, found.commands)
  return found.commands
}
