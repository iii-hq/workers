/** What can be done with a conversation as a whole. One entry for each, drawn as buttons in its details. */

import type { ConfirmOptions } from '@iii-dev/console-ui'
import { Archive, ArchiveRestore, LogOut } from '@iii-workers/icons'
import type { ComponentType } from 'react'
import type { Conversation } from './api'
import type { Screen } from './screen'

/** The conversation, and what an entry can use. */
export interface OnConversation {
  conversation: Conversation
  screen: Screen
  confirm(options: ConfirmOptions): Promise<boolean>
  /** The person is not in it any more. */
  left(): void
}

/** In the order they are listed. */
const GROUPS = ['end'] as const

export interface ConversationAction {
  id: string
  label(on: OnConversation): string
  icon(on: OnConversation): ComponentType<{ size?: number }>
  group: (typeof GROUPS)[number]
  when(on: OnConversation): boolean
  /** Shown, and not to be pressed now. */
  waits?(on: OnConversation): boolean
  run(on: OnConversation): unknown
}

const ownChannel = ({ conversation: c, screen }: OnConversation) =>
  c.kind !== 'direct' && !c.main && !screen.outside && c.member

export const CONVERSATION_ACTIONS: readonly ConversationAction[] = [
  {
    id: 'leave',
    label: () => 'Leave channel',
    icon: () => LogOut,
    group: 'end',
    when: (on) => ownChannel(on) && !on.conversation.archived,
    waits: (on) => !on.screen.status.online,
    run: async ({ conversation: c, screen: { act, model }, confirm, left }) => {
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
    },
  },
  {
    id: 'archive',
    label: ({ conversation: c }) => (c.archived ? 'Restore channel' : 'Archive channel'),
    icon: ({ conversation: c }) => (c.archived ? ArchiveRestore : Archive),
    group: 'end',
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

/** What can be done with this conversation now, by group. */
export const conversationMenu = (on: OnConversation): ConversationAction[][] =>
  GROUPS.map((group) => CONVERSATION_ACTIONS.filter((a) => a.group === group && a.when(on))).filter((g) => g.length > 0)
