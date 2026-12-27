/**
 * What goes wrong around the model, as one row per spell instead of one card
 * per failure: a provider that is down, a usage limit, a sign-in that ended,
 * and iii's own tries in between. Only for display: the transcript keeps a
 * `turn-failure` for each, which the limit card and the export read.
 */
import {
  classifyTurnFailure,
  SEND_FAILED_CODE,
  type TurnFailureCategory,
} from '@/lib/turn-failure'
import type { Message, ModelTrouble, SystemMessage } from '@/types/chat'

export interface TroubleNow {
  /** A turn runs. */
  working: boolean
  /** When the chat carries on by itself (epoch ms), if it waits for that. */
  carriesOnAt: number | null
  /** The chat belongs to a schedule: most prompts in it are nobody's word. */
  scheduled?: boolean
}

interface Spell {
  category: TurnFailureCategory
  /** The person has to put it right: it doesn't pass by itself. */
  needsPerson: boolean
  /** `null` where the record names none: a try says less than the failure. */
  provider: string | null
  account: string | null
  events: SystemMessage[]
  /** When something else went wrong after it: until then at the latest. */
  replacedAt?: number
}

/** A failure or a try after one. A send that never left the page keeps its
 *  card: nothing but the person sends it again. */
function isTrouble(message: Message): message is SystemMessage {
  if (message.role !== 'system') return false
  if (message.recovery) return message.recovery.status === 'recovering'
  return (
    message.kind === 'turn-failure' &&
    message.technicalDetails?.code !== SEND_FAILED_CODE
  )
}

const isRecovered = (message: Message) =>
  message.role === 'system' && message.recovery?.status === 'recovered'

/** The person stopped the turn, so nothing is tried any more. */
const isStopNotice = (message: Message) =>
  message.role === 'system' && message.id.endsWith('_stopped')

/** The model answered: with words that are whole or still coming, a picture,
 *  or a call. */
function gotThrough(message: Message): boolean {
  if (message.role === 'function-call') return true
  return (
    message.role === 'assistant' &&
    message.stopReason !== 'error' &&
    message.stopReason !== 'aborted' &&
    (message.content.trim() !== '' || Boolean(message.pictures?.length))
  )
}

/** The key a client sends with what somebody typed. */
const TYPED_ID = /^(?:e_idem_)?(?:msg-|cc_(?!peer_))/

/** Whether the person wrote it, and so knows of what stands above. In a chat
 *  that belongs to a schedule only the id tells them from it. */
function isPersons(message: Message, scheduled: boolean): boolean {
  if (message.role !== 'user' || message.command) return false
  if (scheduled) return TYPED_ID.test(message.id)
  return !(
    message.notification ||
    message.reaction ||
    message.spawn ||
    message.validation
  )
}

function spellOf(message: SystemMessage): Spell {
  const { category, owner } = classifyTurnFailure(message)
  return {
    category,
    needsPerson: message.kind === 'turn-failure' && owner === 'user',
    provider: message.technicalDetails?.provider ?? null,
    account: message.failure?.usageLimit?.account ?? null,
    events: [message],
  }
}

const agree = (a: string | null, b: string | null) =>
  a === null || b === null || a === b

const isSame = (a: Spell, b: Spell) =>
  a.category === b.category &&
  agree(a.provider, b.provider) &&
  agree(a.account, b.account)

/** iii or the person got over it: the row is history, and may fold or hide. */
export const isTroubleOver = (message: Message) =>
  message.role === 'system' && message.trouble?.state === 'over'

/** A turn failed on it, also once a later one got through. After a try of
 *  iii's own the same turn went on. */
export function turnFailedOn(message: Message): boolean {
  if (message.role !== 'system') return false
  const { trouble } = message
  if (!trouble) return message.kind === 'turn-failure'
  return (
    trouble.state !== 'over' ||
    trouble.events.some((event) => event.kind === 'turn-failure')
  )
}

const sameEvents = (a: readonly SystemMessage[], b: readonly SystemMessage[]) =>
  a.length === b.length && a.every((event, i) => event === b[i])

/**
 * `messages` with each spell as one `model-trouble` row, where its newest event
 * stands. The same array when there is none, and the same row while nothing
 * about it changed, so a reply that is being written draws nothing twice.
 */
export function createModelTroubles() {
  let drawn = new Map<string, SystemMessage>()

  return (messages: Message[], now: TroubleNow): Message[] => {
    const spells: {
      spell: Spell
      state: ModelTrouble['state']
      until?: number
    }[] = []
    // What nobody got over yet, the newest last. Two different things can be
    // wrong at a time, and each is a row of its own.
    let pending: Spell[] = []
    const settle = (settled: (spell: Spell) => boolean, until?: number) => {
      for (const spell of pending) {
        if (settled(spell)) {
          spells.push({
            spell,
            state: 'over',
            until: spell.replacedAt ?? until,
          })
        }
      }
      pending = pending.filter((spell) => !settled(spell))
    }
    const all = () => true
    let recovered = false
    for (const message of messages) {
      if (isTrouble(message)) {
        const next = spellOf(message)
        const before = pending.find((spell) => isSame(spell, next))
        pending = pending.filter((spell) => spell !== before)
        // Another account or provider has the same trouble: the chat moved
        // on to it, and nobody has to put the first one right for it.
        settle((spell) => spell.category === next.category)
        for (const spell of pending) {
          if (!spell.needsPerson) spell.replacedAt ??= message.createdAt
        }
        pending.push(
          before
            ? {
                ...next,
                needsPerson: before.needsPerson || next.needsPerson,
                provider: next.provider ?? before.provider,
                account: next.account ?? before.account,
                events: [...before.events, message],
              }
            : next,
        )
      } else if (isRecovered(message)) {
        recovered = true
        settle(all, message.createdAt)
      } else if (gotThrough(message)) {
        settle(all, message.createdAt)
      } else if (isStopNotice(message)) {
        // Stop signs nobody in, and brings no limit back.
        settle((spell) => !spell.needsPerson)
      } else if (isPersons(message, now.scheduled === true)) {
        settle(all)
      }
    }
    const goesOn = now.working || now.carriesOnAt !== null
    const newest = pending.at(-1)
    for (const spell of pending) {
      const older = spell.needsPerson ? 'needs-you' : 'over'
      spells.push({
        spell,
        state: spell !== newest ? older : goesOn ? 'holding' : 'needs-you',
        until: spell.replacedAt,
      })
    }
    if (spells.length === 0 && !recovered) return messages

    const next = new Map<string, SystemMessage>()
    const places = new Map<Message, string>()
    const events = new Set<Message>()
    for (const { spell, state, until } of spells) {
      const last = spell.events[spell.events.length - 1]
      // The first one's, so an open row stays open when the next comes in.
      const { id } = spell.events[0]
      for (const event of spell.events) events.add(event)
      places.set(last, id)
      const trouble: ModelTrouble = {
        state,
        category: spell.category,
        events: spell.events,
        since: spell.events[0].createdAt,
        until: until ?? null,
        carriesOnAt: state === 'holding' ? now.carriesOnAt : null,
      }
      const before = drawn.get(id)
      const kept =
        before?.trouble &&
        before.trouble.state === trouble.state &&
        before.trouble.until === trouble.until &&
        before.trouble.carriesOnAt === trouble.carriesOnAt &&
        sameEvents(before.trouble.events, trouble.events)
      next.set(
        id,
        kept
          ? before
          : {
              id,
              role: 'system',
              kind: 'model-trouble',
              content: last.content,
              createdAt: last.createdAt,
              trouble,
            },
      )
    }
    drawn = next
    return messages.flatMap((message) => {
      if (isRecovered(message)) return []
      if (!events.has(message)) return [message]
      const row = next.get(places.get(message) ?? '')
      return row ? [row] : []
    })
  }
}
