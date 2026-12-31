/** What can be done with a message: its menu. One entry for each. */
import { type IconName, iii } from '@iii-dev/native-ui'
import type { Linked, Message } from './api'
import { act, call } from './api'
import { pickFile } from './pages/files'
import { forwardMessage } from './pages/forward'
import { quoteIn } from './quote'
import { outside, status } from './state'

/** The message, and what an entry can use. */
export interface OnMessage {
  message: Message
  /** The person may write here. */
  writable: boolean
  /** It is shown in its thread. */
  thread: boolean
  /** Opens the emoji to choose from. */
  react(): void
  reply(): void
  edit(): void
  /** Opens the usual moments to choose from. */
  remind(): void
}

/** In the order they are listed. What stands in `more` is behind "More…". */
const GROUPS = ['waiting', 'first', 'more'] as const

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
export const wordsOf = (m: Message) =>
  m.forward ? [m.forward.note, m.forward.text].filter(Boolean).join('\n\n') : m.text

export const copyLink = (message: string) =>
  act(async () => {
    const { link } = await call<Linked>('message::link', { message })
    await iii.clipboard.writeText(link)
    iii.ui.toast('Link copied')
  })

export const pin = (message: string, on: boolean) => act(() => call('message::pin', { message, on }))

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
    id: 'react',
    label: 'React',
    icon: 'heart',
    group: 'first',
    when: (on) => on.writable,
    run: (on) => on.react(),
  },
  {
    id: 'reply',
    label: 'Reply in a thread',
    icon: 'message-square',
    group: 'first',
    when: (on) => !on.thread,
    run: (on) => on.reply(),
  },
  {
    id: 'save',
    label: (m) => (m.saved ? 'Remove from Later' : 'Save for later'),
    icon: 'flag',
    group: 'first',
    when: () => !outside(),
    run: ({ message: m }) => act(() => call('saved::set', { message: m.id, on: !m.saved })),
  },
  {
    id: 'forward',
    label: 'Forward…',
    icon: 'arrow-right',
    group: 'first',
    when: () => !outside(),
    run: ({ message: m }) => forwardMessage(m),
  },
  {
    id: 'link',
    label: 'Copy link',
    icon: 'link',
    group: 'first',
    when: () => true,
    run: ({ message: m }) => copyLink(m.id),
  },
  {
    id: 'quote',
    label: 'Quote',
    icon: 'message-square-more',
    group: 'more',
    when: (on) => on.writable,
    run: ({ message: m, thread }) => quoteIn(thread ? (m.thread ?? m.id) : m.conversation, m.id),
  },
  {
    id: 'copy',
    label: 'Copy text',
    icon: 'copy',
    group: 'more',
    when: (on) => wordsOf(on.message) !== '',
    run: ({ message: m }) => act(() => iii.clipboard.writeText(wordsOf(m))),
  },
  {
    id: 'files',
    label: (m) => (m.files.length === 1 ? 'Open file' : 'Open files'),
    icon: 'paperclip',
    group: 'more',
    when: (on) => on.message.files.length > 0,
    run: (on) => pickFile(on.message),
  },
  {
    id: 'pin',
    label: (m) => (m.pinned ? 'Unpin' : 'Pin to channel'),
    icon: (m) => (m.pinned ? 'pin-off' : 'pin'),
    group: 'more',
    when: (on) => on.writable && !!status()?.can.pins,
    run: ({ message: m }) => pin(m.id, !m.pinned),
  },
  {
    id: 'remind',
    label: (m) => (m.reminder === null ? 'Remind me…' : 'Remove the reminder'),
    icon: 'timer',
    group: 'more',
    when: () => !outside(),
    run: (on) =>
      on.message.reminder === null
        ? on.remind()
        : act(() => call('reminder::done', { id: on.message.id, remove: true })),
  },
  {
    id: 'unread',
    label: 'Mark unread from here',
    icon: 'eye-off',
    group: 'more',
    when: (on) => !on.message.mine,
    run: ({ message: m }) =>
      act(async () => {
        await call('conversation::read', { conversation: m.conversation, seq: Math.max(0, m.seq - 1) })
        iii.ui.toast('Marked unread')
      }),
  },
  {
    id: 'edit',
    label: 'Edit',
    icon: 'pencil',
    group: 'more',
    when: (on) => on.message.mine && on.writable && (on.message.text !== '' || !!on.message.forward),
    run: (on) => on.edit(),
  },
  {
    id: 'delete',
    label: 'Delete',
    icon: 'trash-2',
    group: 'more',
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

const of = (group: MessageAction['group'], on: OnMessage) =>
  MESSAGE_ACTIONS.filter((a) => a.group === group && a.when(on)).map((a) => drawn(a, on))

/** The menu of a message, as the app draws it. One that was not sent has nothing but to send it, or not. */
export const menuOf = (on: OnMessage): Entry[] => of(sent(on) ? 'first' : 'waiting', on)

/** What is behind "More…". */
export const moreOf = (on: OnMessage): Entry[] => (sent(on) ? of('more', on) : [])
