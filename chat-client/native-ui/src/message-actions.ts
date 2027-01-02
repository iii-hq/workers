/** What can be done with a message: its menu. One entry for each. */
import { type IconName, iii } from '@iii-dev/native-ui'
import type { Linked, Message } from './api'
import { act, call } from './api'
import { newIcon } from './drawn'
import { pickFile } from './pages/files'
import { forwardMessage } from './pages/forward'
import { joined } from './parts'
import { quoteIn } from './quote'
import { outside, status } from './state'
import { hasTickets } from './things'

/** The message, and what an entry can use. */
export interface OnMessage {
  message: Message
  /** The person may write here. */
  writable: boolean
  /** It is shown in its thread. */
  thread: boolean
  reply(): void
  edit(): void
  /** Opens the usual moments to choose from. */
  remind(): void
  /** Chooses an agent for it. */
  agent(): void
  /** Looks its title over. */
  ticket(): void
}

/** In the order they are listed, with a line between them, as in the ADE. */
const GROUPS = ['waiting', 'answer', 'keep', 'hand', 'change'] as const

export interface MessageAction {
  id: string
  label: string | ((message: Message) => string)
  icon: IconName | ((message: Message) => IconName)
  group: (typeof GROUPS)[number]
  destructive?: boolean
  /** It asks first, over what is open. */
  asks?: boolean
  when(on: OnMessage): boolean
  run(on: OnMessage): unknown
}

/** The others have it: it is neither on its way nor stuck here. */
const sent = ({ message: m }: OnMessage) => !m.sending && !m.error

/** What it says, or what the message it passed on says. */
export const wordsOf = (m: Message) => (m.forward ? joined('\n\n', m.forward.note, m.forward.text) : m.text)

export const copyLink = (message: string) =>
  act(async () => {
    const { link } = await call<Linked>('message::link', { message })
    await iii.clipboard.writeText(link)
    iii.ui.toast('Link copied')
  })

export const pin = (message: string, on: boolean) => act(() => call('message::pin', { message, on }))

export const hasAgents = () => !outside() && !!status()?.can.agents

export const MESSAGE_ACTIONS: readonly MessageAction[] = [
  {
    id: 'retry',
    label: 'Send again',
    icon: 'send',
    group: 'waiting',
    when: (on) => !!on.message.error,
    run: ({ message: m }) => act(() => call('message::retry', { id: m.outbox_id })),
  },
  {
    id: 'discard',
    label: (m) => (m.error ? 'Discard' : "Don't send"),
    icon: 'trash-2',
    group: 'waiting',
    destructive: true,
    when: (on) => !sent(on),
    run: ({ message: m }) => act(() => call('message::discard', { id: m.outbox_id })),
  },
  {
    id: 'reply',
    label: 'Reply in a thread',
    icon: () => newIcon('message-square-text', 'message-square'),
    group: 'answer',
    when: (on) => !on.thread,
    run: (on) => on.reply(),
  },
  {
    id: 'quote',
    label: 'Quote',
    icon: () => newIcon('message-square-quote', 'message-square-more'),
    group: 'answer',
    when: (on) => on.writable,
    run: ({ message: m, thread }) => quoteIn(thread ? (m.thread ?? m.id) : m.conversation, m.id),
  },
  {
    id: 'forward',
    label: 'Forward…',
    icon: 'send',
    group: 'answer',
    when: () => !outside(),
    run: ({ message: m }) => forwardMessage(m),
  },
  {
    id: 'link',
    label: 'Copy link',
    icon: 'link',
    group: 'answer',
    when: () => true,
    run: ({ message: m }) => copyLink(m.id),
  },
  {
    id: 'copy',
    label: 'Copy text',
    icon: 'copy',
    group: 'answer',
    when: (on) => wordsOf(on.message) !== '',
    run: ({ message: m }) => act(() => iii.clipboard.writeText(wordsOf(m))),
  },
  {
    id: 'files',
    label: (m) => (m.files.length === 1 ? 'Open file' : 'Open files'),
    icon: 'paperclip',
    group: 'answer',
    when: (on) => on.message.files.length > 0,
    run: (on) => pickFile(on.message),
  },
  {
    id: 'save',
    label: (m) => (m.saved ? 'Remove from Later' : 'Save for later'),
    icon: 'flag',
    group: 'keep',
    when: () => !outside(),
    run: ({ message: m }) => act(() => call('saved::set', { message: m.id, on: !m.saved })),
  },
  {
    id: 'remind',
    label: (m) => (m.reminder === null ? 'Remind me…' : 'Remove the reminder'),
    icon: 'clock',
    group: 'keep',
    when: () => !outside(),
    run: (on) =>
      on.message.reminder === null
        ? on.remind()
        : act(() => call('reminder::done', { id: on.message.id, remove: true })),
  },
  {
    id: 'pin',
    label: (m) => (m.pinned ? 'Unpin' : 'Pin to channel'),
    icon: (m) => (m.pinned ? 'pin-off' : 'pin'),
    group: 'keep',
    when: (on) => on.writable && !!status()?.can.pins,
    run: ({ message: m }) => pin(m.id, !m.pinned),
  },
  {
    id: 'unread',
    label: 'Mark unread from here',
    icon: 'inbox',
    group: 'keep',
    when: (on) => !on.message.mine,
    run: ({ message: m }) =>
      act(async () => {
        await call('conversation::read', { conversation: m.conversation, seq: Math.max(0, m.seq - 1) })
        iii.ui.toast('Marked unread')
      }),
  },
  {
    id: 'agent',
    label: 'Give it to an agent',
    icon: 'bot',
    group: 'hand',
    when: hasAgents,
    run: (on) => on.agent(),
  },
  {
    id: 'ticket',
    label: 'Make a ticket of it',
    icon: 'kanban',
    group: 'hand',
    when: () => !outside() && hasTickets(),
    run: (on) => on.ticket(),
  },
  {
    id: 'edit',
    label: 'Edit',
    icon: 'pencil',
    group: 'change',
    when: (on) => on.message.mine && on.writable && (on.message.said !== '' || !!on.message.forward),
    run: (on) => on.edit(),
  },
  {
    id: 'delete',
    label: 'Delete',
    icon: 'trash-2',
    group: 'change',
    destructive: true,
    asks: true,
    when: (on) => on.message.mine && on.writable,
    run: async ({ message: m }) => {
      const yes = await iii.ui.confirm({
        title: 'Delete this message?',
        message:
          'It is deleted for everyone, with its files. Copies that somebody forwarded stay where they are. This cannot be undone.',
        confirm: 'Delete',
        destructive: true,
      })
      if (yes) await act(() => call('message::delete', { message: m.id }), `delete ${m.id}`)
    },
  },
]

/** One entry, as it is drawn for this message. */
const drawn = (a: MessageAction, on: OnMessage) => ({
  id: a.id,
  label: typeof a.label === 'string' ? a.label : a.label(on.message),
  icon: typeof a.icon === 'string' ? a.icon : a.icon(on.message),
  destructive: !!a.destructive,
  asks: !!a.asks,
  run: () => a.run(on),
})
export type Entry = ReturnType<typeof drawn>

/** The menu of a message, by group. One that was not sent has nothing but to send it, or not. */
export const menuOf = (on: OnMessage): Entry[][] =>
  GROUPS.filter((group) => (group === 'waiting') !== sent(on))
    .map((group) => MESSAGE_ACTIONS.filter((a) => a.group === group && a.when(on)).map((a) => drawn(a, on)))
    .filter((entries) => entries.length > 0)

/** Whether it can be reacted to. */
export const takesReactions = (on: OnMessage) => sent(on) && on.writable
