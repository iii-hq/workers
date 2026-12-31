/** What can be done with a message that was sent: its menu and the buttons over it. One entry for each. */

import { copyText } from '@iii-dev/console-ui/format'
import {
  Bookmark,
  BookmarkPlus,
  Clock,
  Copy,
  CornerDownRight,
  EyeOff,
  Link,
  MessageSquareQuote,
  MessageSquareText,
  PenLine,
  Pin,
  PinOff,
  Trash2,
} from '@iii-workers/icons'
import type { ComponentType } from 'react'
import type { Linked, Message } from './api'
import { Smile } from './icons'
import { READY } from './ready'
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
  /** Absent inside a thread. */
  reply?(message: Message): void
}

/** The message, and what an entry can use. */
export interface OnMessage {
  message: Message
  canWrite: boolean
  /** The buttons over the message are out of reach: what they do is in the menu, too. */
  touch: boolean
  actions: MessageActions
  /** Opens the emoji to choose from. */
  pick(): void
  screen: Screen
}

/** In the order they are listed, with a line between them. */
const GROUPS = ['answer', 'change', 'pass', 'keep', 'delete'] as const

export interface MessageAction {
  id: string
  label: string | ((message: Message) => string)
  /** Of the message: a pinned one shows how to unpin it. */
  icon(message: Message): ComponentType<{ size?: number }>
  group: (typeof GROUPS)[number]
  /** A button that shows over the message. In the menu only where that is out of reach. */
  bar?: boolean
  /** In the bar: it is on. */
  on?(message: Message): boolean
  /** It opens the usual moments to choose from. */
  moments?: boolean
  when(on: OnMessage): boolean
  run(on: OnMessage): unknown
  /** For what shows nothing by itself: said in its place for a moment, when `run` answers true. */
  done?: string
}

/** Whether something can be sent from this machine at all. */
const writes = (on: OnMessage) => !on.screen.outside

export const MESSAGE_ACTIONS: readonly MessageAction[] = [
  {
    id: 'react',
    label: 'More reactions',
    icon: () => Smile,
    group: 'answer',
    when: (on) => on.canWrite && on.touch,
    run: (on) => on.pick(),
  },
  {
    id: 'reply',
    label: 'Reply in a thread',
    icon: () => MessageSquareText,
    group: 'answer',
    bar: true,
    when: (on) => on.canWrite && !!on.actions.reply,
    run: (on) => on.actions.reply?.(on.message),
  },
  {
    id: 'save',
    label: (m) => (m.saved ? 'Remove from Later' : 'Save for later'),
    icon: (m) => (m.saved ? Bookmark : BookmarkPlus),
    group: 'answer',
    bar: true,
    on: (m) => m.saved,
    when: () => READY.saved,
    run: ({ screen, message: m }) => screen.act(() => screen.model.call('saved::set', { message: m.id, on: !m.saved })),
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
    id: 'quote',
    label: 'Quote',
    icon: () => MessageSquareQuote,
    group: 'pass',
    when: (on) => on.canWrite,
    run: (on) => on.actions.quote(on.message),
  },
  {
    id: 'forward',
    label: 'Forward…',
    icon: () => CornerDownRight,
    group: 'pass',
    when: writes,
    run: (on) => on.actions.forward(on.message),
  },
  {
    id: 'copy',
    label: 'Copy text',
    icon: () => Copy,
    group: 'pass',
    when: (on) => wordsOf(on.message) !== '',
    run: (on) => copyText(wordsOf(on.message)),
    done: 'Copied',
  },
  {
    id: 'link',
    label: 'Copy link',
    icon: () => Link,
    group: 'pass',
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
    id: 'pin',
    label: (m) => (m.pinned ? 'Unpin' : 'Pin to channel'),
    icon: (m) => (m.pinned ? PinOff : Pin),
    group: 'keep',
    when: (on) => on.canWrite && on.screen.status.can.pins,
    run: ({ screen, message: m }) =>
      screen.act(() => screen.model.call('message::pin', { message: m.id, on: !m.pinned })),
  },
  {
    id: 'remind',
    label: (m) => (m.reminder === null ? 'Remind me' : 'Remove the reminder'),
    icon: () => Clock,
    group: 'keep',
    moments: true,
    when: () => READY.reminders,
    run: ({ screen, message: m }) => screen.act(() => screen.model.call('reminder::done', { id: m.id, remove: true })),
  },
  {
    id: 'unread',
    label: 'Mark unread from here',
    icon: () => EyeOff,
    group: 'keep',
    when: (on) => !!on.actions.unread && !on.message.mine,
    run: (on) => on.actions.unread?.(on.message),
  },
  {
    id: 'delete',
    label: 'Delete',
    icon: () => Trash2,
    group: 'delete',
    when: (on) => on.message.mine && on.canWrite,
    run: (on) => on.actions.remove(on.message),
  },
]

/** What it says, or what the message it passed on says. */
export const wordsOf = (m: Message) =>
  m.forward ? [m.forward.note, m.forward.text].filter(Boolean).join('\n\n') : m.text

export const labelOf = (a: MessageAction, m: Message) => (typeof a.label === 'function' ? a.label(m) : a.label)

/** Of a message that was deleted only its place is left, and the thread under it. */
const allowed = (a: MessageAction, on: OnMessage) => (!on.message.deleted || a.id === 'link') && a.when(on)

/** The menu of a message, by group. */
export const menuOf = (on: OnMessage): MessageAction[][] =>
  GROUPS.map((group) =>
    MESSAGE_ACTIONS.filter((a) => a.group === group && (!a.bar || on.touch) && allowed(a, on)),
  ).filter((g) => g.length > 0)

export const barOf = (on: OnMessage): MessageAction[] => MESSAGE_ACTIONS.filter((a) => a.bar && allowed(a, on))
