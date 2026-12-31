/**
 * What the person writes, beside the conversations: their drafts, which are the same on all their machines, what goes
 * out later, and the emoji of the team. Nothing of it is kept on the device: the worker has it.
 */
import { createSignal } from '@iii-dev/native-ui'
import { DraftSync } from '../../ui/src/draft-sync'
import { oneAtATime } from '../../ui/src/reads'
import type { Command, DraftItem, Place, Scheduled, TeamEmoji } from './api'
import { call, hear, inside, touches } from './api'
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

export const drafts = new DraftSync({ text: textIn, put })
drafts.saves((draft) => call('draft::set', draft))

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

/** Reads it all, and sends what was written while nobody took it. */
export async function readWriting() {
  await Promise.all([readDrafts(), readScheduled(), readEmoji()])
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
