/** What can be done with a conversation as a whole: its menu. One entry for each. */
import { type IconName, iii } from '@iii-dev/native-ui'
import type { Conversation } from './api'
import { call } from './api'
import { setOpen } from './state'

/** In the order they are listed. The menu of the app has no lines between them. */
const GROUPS = ['about', 'end'] as const

export interface ConversationAction {
  id: string
  label(c: Conversation): string
  icon(c: Conversation): IconName
  group: (typeof GROUPS)[number]
  destructive?: boolean
  when(c: Conversation): boolean
  /** What fails is said by who shows the menu, and the lists are read again after it. */
  run(c: Conversation): unknown
}

export const CONVERSATION_ACTIONS: readonly ConversationAction[] = [
  {
    id: 'mute',
    label: (c) => (c.muted ? 'Unmute' : 'Mute'),
    icon: (c) => (c.muted ? 'bell' : 'volume-x'),
    group: 'about',
    when: () => true,
    run: (c) => call('conversation::mute', { conversation: c.id, muted: !c.muted }),
  },
  {
    id: 'people',
    label: () => 'People',
    icon: () => 'users',
    group: 'about',
    when: () => true,
    run: (c) => iii.nav.push('members', { conversation: c.id }),
  },
  {
    id: 'leave',
    label: () => 'Leave channel',
    icon: () => 'log-out',
    group: 'end',
    destructive: true,
    when: (c) => c.kind !== 'direct' && !c.main,
    run: async (c) => {
      const yes = await iii.ui.confirm({
        title: `Leave #${c.title}?`,
        message:
          c.kind === 'private' ? 'To come back, somebody in it has to add you.' : 'You can join again when you want.',
        confirm: 'Leave',
        destructive: true,
      })
      if (!yes) return
      await call('conversation::leave', { conversation: c.id })
      setOpen(null)
    },
  },
]

/** The menu of a conversation, as the app draws it. */
export const menuOf = (c: Conversation) =>
  GROUPS.flatMap((group) => CONVERSATION_ACTIONS.filter((a) => a.group === group && a.when(c))).map((a) => ({
    label: a.label(c),
    icon: a.icon(c),
    ...(a.destructive ? { destructive: true } : {}),
    run: () => a.run(c),
  }))
