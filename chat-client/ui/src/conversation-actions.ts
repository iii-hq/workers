/** What can be done with a conversation as a whole: its menu, and the buttons in its details. One entry for each. */

import type { ConfirmOptions } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import {
  Archive,
  ArchiveRestore,
  Bell,
  FolderInput,
  Link,
  List,
  LogOut,
  MailCheck,
  PenLine,
  Pin,
  Star,
  User,
  Users,
} from '@iii-workers/icons'
import type { ComponentType } from 'react'
import type { Conversation } from './api'
import { StarLine } from './icons'
import type { Screen } from './screen'

/** The conversation, and what an entry can use. */
export interface OnConversation {
  conversation: Conversation
  screen: Screen
  confirm(options: ConfirmOptions): Promise<boolean>
  /** Asks for the name of a section that is made around the conversation. */
  newSection(): void
  /** Asks for another name of the channel. */
  rename(): void
  /** The person is not in it any more. */
  left(): void
  /** The menu of the conversation on screen, and not of its row in the list. */
  open?: boolean
}

/** Asks first. A private channel that the last one leaves is lost. */
export async function leave({
  conversation: c,
  screen: { act, model },
  confirm,
  left,
}: Pick<OnConversation, 'conversation' | 'screen' | 'confirm' | 'left'>) {
  const last = c.kind === 'private' && c.people.length === 1
  const yes = await confirm({
    title: last ? `Leave #${c.title} for good?` : `Leave #${c.title}?`,
    description: last
      ? 'You are the last one here. Once you leave, nobody can open this channel again, not even you, and what was said in it is lost.'
      : c.kind === 'private'
        ? 'You will not see it any more, until somebody in it adds you again.'
        : 'You can join again at any time.',
    confirmLabel: last ? 'Leave and lose it' : 'Leave',
    ...(last ? { tone: 'danger' as const } : {}),
  })
  if (yes && (await act(() => model.call('conversation::leave', { conversation: c.id })))) left()
}

/** In the order they are listed, with a line between them. */
const GROUPS = ['about', 'own', 'end'] as const

export interface ConversationAction {
  id: string
  label(on: OnConversation): string
  /** Its words as a button in the details. Without them it is not there. */
  button?(on: OnConversation): string
  icon(on: OnConversation): ComponentType<{ size?: number }>
  /** Where it stands in the menu. Without one it is only a button. */
  group?: (typeof GROUPS)[number]
  /** Opens a menu of its own, which ./conversation-menu.tsx draws. */
  sub?: 'sections' | 'notifications'
  when(on: OnConversation): boolean
  /** Shown, and not to be pressed now. */
  waits?(on: OnConversation): boolean
  run?(on: OnConversation): unknown
}

/** One of the person's own list. */
const theirs = ({ conversation: c, screen }: OnConversation) => c.member && !screen.outside

/** The other one, between two. */
const other = ({ conversation: c, screen }: OnConversation) =>
  c.kind === 'direct' && c.people.length === 2 ? c.people.find((p) => p.name !== screen.me?.name) : undefined

const ownChannel = (on: OnConversation) => theirs(on) && on.conversation.kind !== 'direct' && !on.conversation.main

export const CONVERSATION_ACTIONS: readonly ConversationAction[] = [
  {
    id: 'details',
    label: () => 'Details',
    icon: () => List,
    group: 'about',
    when: (on) => !!on.open,
    run: ({ screen }) => screen.show({ is: 'details' }),
  },
  {
    id: 'person',
    label: () => 'Profile',
    icon: () => User,
    group: 'about',
    when: (on) => !!on.open && other(on) !== undefined,
    run: (on) => {
      const person = other(on)
      if (person) on.screen.openPerson(person.name)
    },
  },
  {
    id: 'people',
    label: ({ conversation: c }) => `People ${c.people.length}`,
    icon: () => Users,
    group: 'about',
    when: (on) => !!on.open && (on.conversation.kind !== 'direct' || on.conversation.people.length > 2),
    run: ({ screen }) => screen.show({ is: 'details', tab: 'people' }),
  },
  {
    id: 'pins',
    label: ({ conversation: c }) => `Pins ${c.pins}`,
    icon: () => Pin,
    group: 'about',
    when: (on) => !!on.open && on.conversation.pins > 0,
    run: ({ screen }) => screen.show({ is: 'details', tab: 'pins' }),
  },
  {
    id: 'read',
    label: () => 'Mark as read',
    icon: () => MailCheck,
    group: 'own',
    when: (on) => theirs(on) && on.conversation.unread > 0,
    run: ({ conversation: c, screen }) => screen.model.read(c.id),
  },
  {
    id: 'star',
    label: ({ conversation: c }) => (c.starred ? 'Remove star' : 'Star'),
    icon: ({ conversation: c }) => (c.starred ? StarLine : Star),
    group: 'own',
    when: theirs,
    run: star,
  },
  {
    id: 'section',
    label: () => 'Move to section',
    icon: () => FolderInput,
    group: 'own',
    sub: 'sections',
    when: theirs,
  },
  {
    id: 'notifications',
    label: () => 'Notifications',
    icon: () => Bell,
    group: 'own',
    sub: 'notifications',
    when: theirs,
  },
  {
    id: 'link',
    label: () => 'Copy link',
    icon: () => Link,
    group: 'own',
    when: () => true,
    run: ({ conversation: c, screen: { act, model } }) =>
      act(async () => copyText((await model.call<{ link: string }>('message::link', { conversation: c.id })).link)),
  },
  {
    id: 'rename',
    label: () => 'Rename channel',
    icon: () => PenLine,
    group: 'end',
    when: (on) => ownChannel(on) && !on.conversation.archived,
    waits: (on) => !on.screen.status.online,
    run: (on) => on.rename(),
  },
  {
    id: 'leave',
    label: () => 'Leave',
    button: () => 'Leave channel',
    icon: () => LogOut,
    group: 'end',
    when: (on) => ownChannel(on) && !on.conversation.archived,
    waits: (on) => !on.screen.status.online,
    run: leave,
  },
  {
    id: 'archive',
    label: archiving,
    button: archiving,
    icon: ({ conversation: c }) => (c.archived ? ArchiveRestore : Archive),
    when: ownChannel,
    waits: (on) => !on.screen.status.online,
    run: async ({ conversation: c, screen: { act, model }, confirm }) => {
      const yes =
        c.archived ||
        (await confirm({
          title: `Archive #${c.title}?`,
          description: 'Nobody can write in it until it is restored. What was said can still be read and found.',
          confirmLabel: 'Archive',
        }))
      if (yes) await act(() => model.call('conversation::update', { conversation: c.id, archived: !c.archived }))
    },
  },
]

function archiving({ conversation: c }: OnConversation): string {
  return c.archived ? 'Restore channel' : 'Archive channel'
}

export function star({ conversation: c, screen: { act, model } }: Pick<OnConversation, 'conversation' | 'screen'>) {
  return act(() => model.call('conversation::star', { conversation: c.id, starred: !c.starred }))
}

/** What can be done with this conversation now, by group. */
export const conversationMenu = (on: OnConversation): ConversationAction[][] =>
  GROUPS.map((group) => CONVERSATION_ACTIONS.filter((a) => a.group === group && a.when(on))).filter((g) => g.length > 0)

/** What its details offer at their end. */
export const conversationButtons = (on: OnConversation): ConversationAction[] =>
  CONVERSATION_ACTIONS.filter((a) => a.button && a.when(on))
