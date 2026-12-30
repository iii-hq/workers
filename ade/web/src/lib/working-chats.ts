/**
 * Who stands in the list's Working section, in which order, and how long a chat
 * stays there after its turn ended.
 *
 * From T3 Code (packages/client-runtime/src/state/threadInbox.ts at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: a chat is judged with its sub-agents, by its row's status
 * and the Needs-you index; one that only waits for an observer is not at work
 * (a watch can last for days). Left out: the list's own order while the section
 * is on, plan mode, guests and other machines.
 */
import { chatStance } from '@/lib/chat-row-activity'
import { mainChatOf, needsPerson } from '@/lib/chat-snooze'
import type { ConvNode } from '@/lib/conversation-tree'
import type { Conversation, Message } from '@/types/chat'

/**
 * How long a chat that stopped keeps its place: the next turn can start moments
 * after one ends, and the row would jump there and back.
 */
export const WORKING_EXIT_GRACE_MS = 2_000

/** A turn that ended this long ago has no next one about to start: the tab was
 *  closed or offline meanwhile. Wide, for a clock that runs ahead. */
const STALE_EXIT_MS = 60_000

/** What the section needs to know of a main chat. */
export interface WorkingInput {
  readonly id: string
  /** It, or one of its sub-agents, is at work and nothing asks. */
  readonly working: boolean
  /** It needs the person, or failed: it comes back without a delay. */
  readonly actionable: boolean
  /** It stands elsewhere whatever it does: pinned, grouped, snoozed, archived. */
  readonly elsewhere: boolean
  /** When the person wrote to it last, as far as this tab knows. */
  readonly sentAt: number | undefined
  readonly updatedAt: number
}

const works = (chat: Conversation) => chatStance(chat) === 'works'

/** Something waits on the person, and the chat waits with it: one that goes on
 *  with its question open is at work, as its row says. */
const waitsForPerson = (chat: Conversation) => needsPerson(chat) && !works(chat)

function someBelow(
  node: ConvNode,
  is: (chat: Conversation) => boolean,
): boolean {
  return node.children.some(
    (child) => is(child.conversation) || someBelow(child, is),
  )
}

/** One a person typed, not one an observer, a spawn or the harness wrote. */
const isTyped = (message: Message): boolean =>
  message.role === 'user' &&
  !message.notification &&
  !message.reaction &&
  !message.spawn &&
  !message.validation

/** The person's last message that is loaded, else when this turn began. */
function lastSentAt(chat: Conversation): number | undefined {
  const message = chat.messages.filter(isTyped).at(-1)
  const began =
    chat.statusSince?.status === 'working' ? chat.statusSince.since : undefined
  return message ? message.createdAt : began
}

/**
 * The main chats that a side chat waits in, or one below it: it has no row that
 * could say so. `listed` are the chats with one, out of `all`.
 */
export function askedBeside(
  listed: readonly Conversation[],
  all: readonly Conversation[],
): ReadonlySet<string> {
  const shown = new Set(listed)
  const byId = new Map(all.map((c) => [c.id, c]))
  return new Set(
    all
      .filter((chat) => !shown.has(chat) && waitsForPerson(chat))
      .map((chat) => mainChatOf(chat, byId).id),
  )
}

export function workingInput(
  node: ConvNode,
  elsewhere: boolean,
  asked = false,
): WorkingInput {
  const chat = node.conversation
  const actionable =
    chatStance(chat) === 'failed' ||
    asked ||
    chat.asksBelow !== undefined ||
    waitsForPerson(chat) ||
    someBelow(node, waitsForPerson)
  return {
    id: chat.id,
    working: !actionable && (works(chat) || someBelow(node, works)),
    actionable,
    elsewhere,
    sentAt: lastSentAt(chat),
    updatedAt: chat.updatedAt,
  }
}

interface State {
  /** Shown in the section, the grace included. */
  shown: boolean
  /** Until when it keeps its place although it stopped. */
  deadline: number | undefined
  /** Its place: it stays while the turn writes on. */
  order: number
}

const NONE: ReadonlyMap<string, number> = new Map()

/**
 * Follows the chats and says which stand in the section: their ids, each with
 * its place (the newest first). One for the page, so a list that is drawn anew
 * finds the same. The answer is the same object while it says the same.
 */
export function createWorkingTracker() {
  const states = new Map<string, State>()
  const listeners = new Set<() => void>()
  let timer: ReturnType<typeof setTimeout> | undefined
  let shown: ReadonlyMap<string, number> = NONE

  const publish = () => {
    const next = new Map(
      [...states]
        .filter(([, state]) => state.shown)
        .map(([id, state]) => [id, state.order]),
    )
    const same =
      next.size === shown.size &&
      [...next].every(([id, order]) => shown.get(id) === order)
    if (same) return
    shown = next.size === 0 ? NONE : next
    for (const listener of listeners) listener()
  }

  const schedule = () => {
    clearTimeout(timer)
    timer = undefined
    const deadlines = [...states.values()].flatMap((s) => s.deadline ?? [])
    if (deadlines.length === 0) return
    timer = setTimeout(
      () => {
        const now = Date.now()
        for (const state of states.values())
          if (state.deadline !== undefined && state.deadline <= now) {
            state.shown = false
            state.deadline = undefined
          }
        schedule()
        publish()
      },
      Math.max(0, Math.min(...deadlines) - Date.now()),
    )
  }

  return {
    subscribe(listener: () => void): () => void {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    getSnapshot: () => shown,
    /** The chats as they are now; `null` while the section is off. */
    observe(chats: readonly WorkingInput[] | null): void {
      const now = Date.now()
      const here = new Set(chats?.map((chat) => chat.id))
      for (const id of states.keys()) if (!here.has(id)) states.delete(id)
      for (const chat of chats ?? []) {
        const before = states.get(chat.id)
        const keeps =
          before?.shown === true &&
          !chat.actionable &&
          !chat.elsewhere &&
          chat.updatedAt > now - STALE_EXIT_MS
        const deadline =
          chat.working || !keeps
            ? undefined
            : (before.deadline ?? now + WORKING_EXIT_GRACE_MS)
        const inside =
          !chat.elsewhere &&
          (chat.working || (deadline !== undefined && deadline > now))
        states.set(chat.id, {
          shown: inside,
          deadline: inside ? deadline : undefined,
          order:
            chat.sentAt ??
            (before?.shown && inside ? before.order : chat.updatedAt),
        })
      }
      schedule()
      publish()
    },
  }
}

export const workingTracker = createWorkingTracker()
