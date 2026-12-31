/**
 * What the person writes, beside the conversations: their drafts, which are the same on all their machines, what goes
 * out later, and the emoji of the team. The worker has it. Only words that it did not take are kept on the device,
 * until it does.
 */
import { createSignal } from '@iii-dev/native-ui'
import { DraftSync } from '../../ui/src/draft-sync'
import { oneAtATime } from '../../ui/src/reads'
import type { Command, DraftItem, Place, Scheduled, TeamEmoji } from './api'
import { call, hear, inside, touches } from './api'
import { forgetKept, joined, keep, leftOver } from './kept'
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

/** What was typed here so long ago gives way to what another machine wrote since. */
const TYPING = 60_000
/** When the person last typed in a field here. */
const typed = new Map<string, number>()

/** Another machine wrote it. What is being typed here stays, unless it goes on there. */
function follow(key: string, text: string) {
  const isTyping = Date.now() - (typed.get(key) ?? 0) < TYPING
  if (!isTyping || text.startsWith(textIn(key))) put(key, text)
}

export const drafts = new DraftSync({ text: textIn, put: follow })
drafts.saves(async (draft) => {
  try {
    await call('draft::set', draft)
    keep(draft, null)
  } catch (error) {
    keep(draft, draft.text)
    throw error
  }
})

/** The person wrote it here. */
export function write(key: string, text: string) {
  typed.set(key, Date.now())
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
  typed.clear()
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
    drafts.take(found.drafts, since)
    setBegun(found.drafts)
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

/** Puts back what was written before the app was closed, when nobody took it then. */
async function putBack() {
  const team = status()?.team?.id
  if (!team || !inside(status())) return
  for (const one of await leftOver(team)) {
    const key = keyOf({ conversation: one.conversation, thread: one.thread ?? null })
    const there = begun().find((d) => keyOf(d) === key)
    // Who is faster than this has begun something else.
    if (typed.has(key)) continue
    drafts.place(key, one.conversation, one.thread)
    put(key, joined(one, there))
  }
}

/** Reads it all, and sends what was written while nobody took it. */
export async function readWriting() {
  await Promise.all([readDrafts(), readScheduled(), readEmoji()])
  await putBack()
  drafts.saveAll()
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
