/** What can be done with a message that was sent: its menu and the buttons over it. One entry for each. */

import { copyText } from '@iii-dev/console-ui/format'
import {
  Bot,
  Clock,
  Copy,
  Flag,
  Inbox,
  Link,
  MessageSquareQuote,
  MessageSquareText,
  PenLine,
  Pin,
  PinOff,
  Reply,
  Send,
  SquareKanban,
  Trash2,
} from '@iii-workers/icons'
import type { ComponentType } from 'react'
import type { Linked, Message } from './api'
import { Smile } from './icons'
import type { Screen } from './screen'

/** What the conversation around a message does with it. */
export interface MessageActions {
  react(message: Message, emoji: string, on: boolean): void
  edit(message: Message): void
  /** What waits to be sent does not go; `again` puts its words back in the field. */
  takeBack(message: Message, again: boolean): void
  remove(message: Message): void
  /** Its words and a link to it, in the field. */
  quote(message: Message): void
  forward(message: Message): void
  unread?(message: Message): void
  /** To one of the person's agents. Absent where none can run. */
  give?(message: Message): void
  /** Absent without a board to put it on. */
  ticket?(message: Message): void
  /** Absent inside a thread. */
  reply?(message: Message): void
}

/** The message, and what an entry can use. */
export interface OnMessage {
  message: Message
  canWrite: boolean
  actions: MessageActions
  /** Opens the emoji to choose from. */
  pick(): void
  screen: Screen
}

/** In the order they are listed, with a line between them. */
const GROUPS = ['answer', 'keep', 'hand', 'change'] as const

export interface MessageAction {
  id: string
  label: string | ((message: Message) => string)
  /** Of the message: a pinned one shows how to unpin it. */
  icon(message: Message): ComponentType<{ size?: number }>
  group: (typeof GROUPS)[number]
  /** A button over the message, too, with this icon. */
  bar?: ComponentType<{ size?: number }>
  /** It is the submenu of moments to be reminded at, which does the rest. */
  reminds?: boolean
  when(on: OnMessage): boolean
  run(on: OnMessage): unknown
  /** For what shows nothing by itself: said in its place for a moment, when `run` answers true. */
  done?: string
}

/** Whether something can be sent, or kept for oneself, from this machine at all. */
const writes = (on: OnMessage) => !on.screen.outside

export const MESSAGE_ACTIONS: readonly MessageAction[] = [
  {
    id: 'reply',
    label: 'Reply in a thread',
    icon: () => MessageSquareText,
    group: 'answer',
    bar: Reply,
    when: (on) => on.canWrite && !!on.actions.reply,
    run: (on) => on.actions.reply?.(on.message),
  },
  {
    id: 'quote',
    label: 'Quote',
    icon: () => MessageSquareQuote,
    group: 'answer',
    when: (on) => on.canWrite,
    run: (on) => on.actions.quote(on.message),
  },
  {
    id: 'forward',
    label: 'Forward…',
    icon: () => Send,
    group: 'answer',
    when: writes,
    run: (on) => on.actions.forward(on.message),
  },
  {
    id: 'link',
    label: 'Copy link',
    icon: () => Link,
    group: 'answer',
    when: () => true,
    run: async ({ screen, message }) => {
      let copied = false
      await screen.act(async () => {
        const { link } = await screen.model.call<Linked>('message::link', { message: message.id })
        copied = await copyText(link)
      })
      return copied
    },
    done: 'Copied',
  },
  {
    id: 'copy',
    label: 'Copy text',
    icon: () => Copy,
    group: 'answer',
    when: (on) => wordsOf(on.message) !== '',
    run: (on) => copyText(wordsOf(on.message)),
    done: 'Copied',
  },
  {
    id: 'react',
    label: 'More reactions',
    icon: () => Smile,
    group: 'answer',
    when: (on) => on.canWrite,
    run: (on) => on.pick(),
  },
  {
    id: 'save',
    label: (m) => (m.saved ? 'Remove from Later' : 'Save for later'),
    icon: () => Flag,
    group: 'keep',
    when: writes,
    run: ({ screen, message: m }) => screen.act(() => screen.model.call('saved::set', { message: m.id, on: !m.saved })),
  },
  {
    id: 'remind',
    label: 'Remind me',
    icon: () => Clock,
    group: 'keep',
    reminds: true,
    when: writes,
    run: () => {},
  },
  {
    id: 'pin',
    label: (m) => (m.pinned ? 'Unpin' : 'Pin to channel'),
    icon: (m) => (m.pinned ? PinOff : Pin),
    group: 'keep',
    when: (on) => on.canWrite && on.screen.status.can.pins,
    run: ({ screen, message: m }) =>
      screen.act(() => screen.model.call('message::pin', { message: m.id, on: !m.pinned })),
  },
  {
    id: 'unread',
    label: 'Mark unread from here',
    icon: () => Inbox,
    group: 'keep',
    when: (on) => !!on.actions.unread && !on.message.mine,
    run: (on) => on.actions.unread?.(on.message),
  },
  {
    id: 'agent',
    label: 'Give it to an agent',
    icon: () => Bot,
    group: 'hand',
    bar: Bot,
    // It answers there.
    when: (on) => on.canWrite && !!on.actions.give,
    run: (on) => on.actions.give?.(on.message),
  },
  {
    id: 'ticket',
    label: 'Make a ticket of it',
    icon: () => SquareKanban,
    group: 'hand',
    when: (on) => writes(on) && !!on.actions.ticket,
    run: (on) => on.actions.ticket?.(on.message),
  },
  {
    id: 'edit',
    label: 'Edit',
    icon: () => PenLine,
    group: 'change',
    when: (on) => on.message.mine && on.canWrite,
    run: (on) => on.actions.edit(on.message),
  },
  {
    id: 'delete',
    label: 'Delete',
    icon: () => Trash2,
    group: 'change',
    when: (on) => on.message.mine && on.canWrite,
    run: (on) => on.actions.remove(on.message),
  },
]

/** It says something without words of the person, too. */
export const hasMore = (m: Message): boolean =>
  m.forward !== null || m.ask !== null || m.voice !== null || m.things.length > 0 || m.files.length > 0

/** One that waits can go back into the field whole. A file and a voice can not: they would be lost on the way. */
export const comesBack = (m: Message): boolean => m.files.length === 0 && m.voice === null

/** What it says, or what the message it passed on says. */
export const wordsOf = (m: Message) =>
  m.forward ? [m.forward.note, m.forward.text].filter(Boolean).join('\n\n') : m.text

export const labelOf = (a: MessageAction, m: Message) => (typeof a.label === 'function' ? a.label(m) : a.label)

/** Of a message that was deleted only its place is left, and the thread under it. */
const allowed = (a: MessageAction, on: OnMessage) => (!on.message.deleted || a.id === 'link') && a.when(on)

/** The menu of a message, by group. */
export const menuOf = (on: OnMessage): MessageAction[][] =>
  GROUPS.map((group) => MESSAGE_ACTIONS.filter((a) => a.group === group && allowed(a, on))).filter((g) => g.length > 0)

export const barOf = (on: OnMessage): MessageAction[] => MESSAGE_ACTIONS.filter((a) => a.bar && allowed(a, on))
