/** What can be done with a conversation as a whole: its menu, and the rows in its details. One entry for each. */
import { type IconName, iii } from '@iii-dev/native-ui'
import type { Conversation } from './api'
import { call } from './api'
import { online, open, outside, readLists, setOpen } from './state'
import { textIn } from './writing'

/** The conversation, and what an entry can use. */
export interface OnConversation {
  conversation: Conversation
  /** Opens the sheet with what the entry needs to know: an entry that does so ends in "…". */
  ask(what: Asks): void
  /** The person is not in it any more. */
  left?(): void
  /** The menu of the conversation on screen, and not of its row in the list. */
  shown?: boolean
}
export type Asks = 'section' | 'notifications'

/** The one that the person leaves here themselves. */
let leaving: string | null = null

/** Somebody took the person out of the conversation that they have open. Who left knows it. */
export async function tellOut({ id, title, kind }: Conversation) {
  if (leaving === id) return
  // What stood in the field a second ago is there, too.
  const wrote = textIn(id).trim() !== ''
  const says = `You are not in ${kind === 'direct' ? 'this conversation' : `#${title}`} any more.`
  if (!wrote) iii.ui.toast(says)
  else if (await iii.ui.toast(`${says} What you wrote is in Drafts and sent.`, { action: 'Open' }))
    void iii.nav.push('drafts', { tab: 'drafts' })
}

/** Asks first. A private channel that the last one leaves is lost. */
export async function leave({ conversation: c, left }: Pick<OnConversation, 'conversation' | 'left'>) {
  const last = c.kind === 'private' && c.people.length === 1
  const yes = await iii.ui.confirm({
    title: last ? `Leave #${c.title} for good?` : `Leave #${c.title}?`,
    message: last
      ? 'You are the last one here. Once you leave, nobody can open this channel again, not even you, and what was said in it is lost.'
      : c.kind === 'private'
        ? 'You will not see it any more, until somebody in it adds you again.'
        : 'You can join again at any time.',
    confirm: last ? 'Leave and lose it' : 'Leave',
    destructive: true,
  })
  if (!yes) return
  leaving = c.id
  await call('conversation::leave', { conversation: c.id })
  left?.()
  if (open() === c.id) setOpen(null)
  await readLists()
}

/** In the order they are listed. The menu of the app has no lines between them. */
const GROUPS = ['about', 'own', 'end'] as const

export interface ConversationAction {
  id: string
  label(c: Conversation): string
  /** Its words as a row of the details. Without them it is not there. */
  row?(c: Conversation): string
  icon(c: Conversation): IconName
  /** Where it stands in the menu. Without one it is only a row. */
  group?: (typeof GROUPS)[number]
  destructive?: boolean
  /** Only with the team's server at hand. */
  online?: boolean
  when(on: OnConversation): boolean
  /** What fails is said by who shows the menu. */
  run(on: OnConversation): unknown
}

/** One of the person's own list. */
const theirs = ({ conversation: c }: OnConversation) => c.member && !outside()
const ownChannel = (on: OnConversation) => theirs(on) && on.conversation.kind !== 'direct' && !on.conversation.main

export const CONVERSATION_ACTIONS: readonly ConversationAction[] = [
  {
    id: 'details',
    label: () => 'Details',
    icon: () => 'list',
    group: 'about',
    when: (on) => !!on.shown,
    run: ({ conversation: c }) => iii.nav.push('details', { conversation: c.id }),
  },
  {
    id: 'read',
    label: () => 'Mark as read',
    icon: () => 'check',
    group: 'own',
    when: (on) => theirs(on) && on.conversation.unread > 0,
    run: ({ conversation: c }) => call('conversation::read', { conversation: c.id }),
  },
  {
    id: 'star',
    label: (c) => (c.starred ? 'Remove star' : 'Star'),
    icon: () => 'star',
    group: 'own',
    when: theirs,
    run: ({ conversation: c }) => call('conversation::star', { conversation: c.id, starred: !c.starred }),
  },
  {
    id: 'section',
    label: () => 'Move to section…',
    icon: () => 'folder',
    group: 'own',
    when: theirs,
    run: (on) => on.ask('section'),
  },
  {
    id: 'notifications',
    label: () => 'Notifications…',
    icon: () => 'bell',
    group: 'own',
    when: theirs,
    run: (on) => on.ask('notifications'),
  },
  {
    id: 'link',
    label: () => 'Copy link',
    icon: () => 'link',
    group: 'own',
    when: () => true,
    run: async ({ conversation: c }) => {
      await iii.clipboard.writeText((await call<{ link: string }>('message::link', { conversation: c.id })).link)
      iii.ui.toast('Link copied')
    },
  },
  {
    id: 'archive',
    label: archiving,
    row: archiving,
    icon: (c) => (c.archived ? 'undo-2' : 'archive'),
    online: true,
    when: ownChannel,
    run: async ({ conversation: c }) => {
      const yes =
        c.archived ||
        (await iii.ui.confirm({
          title: `Archive #${c.title}?`,
          message: 'Nobody can write in it until it is restored. What was said can still be read and found.',
          confirm: 'Archive',
        }))
      if (!yes) return
      await call('conversation::update', { conversation: c.id, archived: !c.archived })
      await readLists()
    },
  },
  {
    id: 'leave',
    label: () => 'Leave',
    row: () => 'Leave channel',
    icon: () => 'log-out',
    group: 'end',
    destructive: true,
    online: true,
    when: (on) => ownChannel(on) && !on.conversation.archived,
    run: leave,
  },
]

function archiving(c: Conversation): string {
  return c.archived ? 'Restore channel' : 'Archive channel'
}

const can = (a: ConversationAction, on: OnConversation) => a.when(on) && (!a.online || online())

/** The menu of a conversation, as the app draws it. What cannot be done now is not in it. */
export const menuOf = (on: OnConversation) =>
  GROUPS.flatMap((group) => CONVERSATION_ACTIONS.filter((a) => a.group === group && can(a, on))).map((a) => ({
    label: a.label(on.conversation),
    icon: a.icon(on.conversation),
    ...(a.destructive ? { destructive: true } : {}),
    run: () => a.run(on),
  }))

/** What its details offer at their end. */
export const rowsOf = (on: OnConversation) => CONVERSATION_ACTIONS.filter((a) => a.row && a.when(on))
