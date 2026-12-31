/** What can be done with a message that was sent: its menu and the buttons over it. One entry for each. */

import { copyText } from '@iii-dev/console-ui/format'
import { Bookmark, BookmarkPlus, Clock, Copy, EyeOff, MessageSquareText, PenLine, Trash2 } from '@iii-workers/icons'
import type { ComponentType } from 'react'
import type { Message } from './api'
import { Smile } from './icons'
import type { Screen } from './screen'

/** What the conversation around a message does with it. */
export interface MessageActions {
  react(message: Message, emoji: string, on: boolean): void
  edit(message: Message): void
  /** What waits to be sent does not go; `again` puts its words back in the field. */
  takeBack(message: Message, again: boolean): void
  remove(message: Message): void
  unread?(message: Message): void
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
const GROUPS = ['words', 'own'] as const

export interface MessageAction {
  id: string
  label: string
  icon: ComponentType<{ size?: number }>
  group: (typeof GROUPS)[number]
  /** Also a button that shows over the message. */
  bar?: boolean
  /** How it is called and drawn while it is on. */
  set?: { is(on: OnMessage): boolean; label: string; icon: ComponentType<{ size?: number }> }
  /** It opens entries of its own: `SUBS` in ./message.tsx. */
  sub?: 'remind'
  when(on: OnMessage): boolean
  run(on: OnMessage): unknown
  /** For what shows nothing by itself: said in its place for a moment, when `run` answers true. */
  done?: string
}

export const MESSAGE_ACTIONS: readonly MessageAction[] = [
  {
    id: 'react',
    label: 'More reactions',
    icon: Smile,
    group: 'words',
    when: (on) => on.canWrite,
    run: (on) => on.pick(),
  },
  {
    id: 'reply',
    label: 'Reply in a thread',
    icon: MessageSquareText,
    group: 'words',
    bar: true,
    when: (on) => on.canWrite && !!on.actions.reply,
    run: (on) => on.actions.reply?.(on.message),
  },
  {
    id: 'save',
    label: 'Save for later',
    icon: BookmarkPlus,
    group: 'words',
    bar: true,
    set: { is: (on) => on.message.saved, label: 'Remove from Later', icon: Bookmark },
    when: (on) => !on.screen.outside && !on.message.deleted,
    run: ({ message: m, screen }) => screen.act(() => screen.model.call('saved::set', { message: m.id, on: !m.saved })),
  },
  {
    id: 'copy',
    label: 'Copy text',
    icon: Copy,
    group: 'words',
    when: (on) => on.message.text !== '',
    run: (on) => copyText(on.message.text),
    done: 'Copied',
  },
  {
    id: 'remind',
    label: 'Remind me',
    icon: Clock,
    group: 'words',
    when: (on) => !on.screen.outside && !on.message.deleted,
    run: () => {},
    sub: 'remind',
  },
  {
    id: 'unread',
    label: 'Mark unread from here',
    icon: EyeOff,
    group: 'words',
    when: (on) => !!on.actions.unread && !on.message.mine,
    run: (on) => on.actions.unread?.(on.message),
  },
  {
    id: 'edit',
    label: 'Edit',
    icon: PenLine,
    group: 'own',
    when: (on) => on.message.mine && on.canWrite,
    run: (on) => on.actions.edit(on.message),
  },
  {
    id: 'delete',
    label: 'Delete',
    icon: Trash2,
    group: 'own',
    when: (on) => on.message.mine && on.canWrite,
    run: (on) => on.actions.remove(on.message),
  },
]

/** What an entry is called and how it is drawn now. */
export const shownAs = (a: MessageAction, on: OnMessage) => (a.set?.is(on) ? a.set : a)

/** The menu of a message, by group. */
export const menuOf = (on: OnMessage): MessageAction[][] =>
  GROUPS.map((group) => MESSAGE_ACTIONS.filter((a) => a.group === group && a.when(on))).filter((g) => g.length > 0)

export const barOf = (on: OnMessage): MessageAction[] => MESSAGE_ACTIONS.filter((a) => a.bar && a.when(on))
