import type { Meta, StoryObj } from '@storybook/react-vite'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { mentionDeleted } from '@/lib/mentions/views'
import { ChatName } from './ChatName'

const CHATS = [
  { id: 'plain', title: 'Fix login bug' },
  {
    id: 'long',
    title:
      'Investigate why the nightly release smoke test keeps timing out on every second run',
  },
  {
    id: 'unbroken',
    title: 'bartholomew.fitzgerald@northwind-industries.example',
  },
  { id: 'rtl', title: 'إصلاح خطأ تسجيل الدخول' },
  { id: 'empty', title: '' },
  { id: 'deleted', title: 'Old release plan' },
]

const meta: Meta<typeof ChatName> = {
  title: 'Chat/ChatName',
  component: ChatName,
  beforeEach: () => {
    publishLiveMentionViews('session', chatMentionViews(CHATS))
    mentionDeleted('session', 'deleted')
    publishLiveMentionViews('session', chatMentionViews(CHATS.slice(0, -1)))
    return () => publishLiveMentionViews('session', new Map())
  },
}
export default meta

/** The titles that break a row: long, unbroken, right to left, empty, gone. */
export const InRows: StoryObj<typeof ChatName> = {
  render: () => (
    <ul className="flex w-72 flex-col gap-2 text-sm text-ink">
      {CHATS.map((chat) => (
        <li key={chat.id} className="flex min-w-0 gap-1">
          <span className="shrink-0 text-ink-faint">Sent by</span>
          <ChatName sessionId={chat.id} />
        </li>
      ))}
    </ul>
  ),
}
