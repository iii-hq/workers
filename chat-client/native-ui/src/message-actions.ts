/** What can be done with a message: its menu. One entry for each. */
import { type IconName, iii } from '@iii-dev/native-ui'
import type { Message } from './api'
import { act, call } from './api'
import { pickFile } from './pages/files'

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
}

/** In the order they are listed. The menu of the app has no lines between them. */
const GROUPS = ['waiting', 'words', 'own'] as const

export interface MessageAction {
  id: string
  label: string | ((message: Message) => string)
  icon: IconName
  group: (typeof GROUPS)[number]
  destructive?: boolean
  when(on: OnMessage): boolean
  run(on: OnMessage): unknown
}

/** The others have it: it is neither on its way nor stuck here. */
const sent = ({ message: m }: OnMessage) => !m.sending && !m.error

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
    group: 'words',
    when: (on) => sent(on) && on.writable,
    run: (on) => on.react(),
  },
  {
    id: 'reply',
    label: 'Reply in a thread',
    icon: 'message-square',
    group: 'words',
    when: (on) => sent(on) && !on.thread,
    run: (on) => on.reply(),
  },
  {
    id: 'copy',
    label: 'Copy text',
    icon: 'copy',
    group: 'words',
    when: (on) => on.message.text !== '',
    run: ({ message: m }) => act(() => iii.clipboard.writeText(m.text)),
  },
  {
    id: 'files',
    label: (m) => (m.files.length === 1 ? 'Open file' : 'Open files'),
    icon: 'paperclip',
    group: 'words',
    when: (on) => on.message.files.length > 0,
    run: (on) => pickFile(on.message),
  },
  {
    id: 'unread',
    label: 'Mark unread from here',
    icon: 'eye-off',
    group: 'words',
    when: (on) => sent(on) && !on.message.mine,
    run: ({ message: m }) =>
      act(() => call('conversation::read', { conversation: m.conversation, seq: Math.max(0, m.seq - 1) })),
  },
  {
    id: 'edit',
    label: 'Edit',
    icon: 'pencil',
    group: 'own',
    when: (on) => sent(on) && on.message.mine && on.writable && on.message.text !== '',
    run: (on) => on.edit(),
  },
  {
    id: 'delete',
    label: 'Delete',
    icon: 'trash-2',
    group: 'own',
    destructive: true,
    when: (on) => sent(on) && on.message.mine && on.writable,
    run: async ({ message: m }) => {
      const yes = await iii.ui.confirm({
        title: 'Delete this message?',
        message: 'It is deleted for everyone, with its files. This cannot be undone.',
        confirm: 'Delete',
        destructive: true,
      })
      if (yes) await act(() => call('message::delete', { message: m.id }))
    },
  },
]

/** The menu of a message, as the app draws it. */
export const menuOf = (on: OnMessage) =>
  GROUPS.flatMap((group) => MESSAGE_ACTIONS.filter((a) => a.group === group && a.when(on))).map((a) => ({
    label: typeof a.label === 'string' ? a.label : a.label(on.message),
    icon: a.icon,
    ...(a.destructive ? { destructive: true } : {}),
    run: () => a.run(on),
  }))
