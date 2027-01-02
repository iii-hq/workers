import type { Meta, StoryObj } from '@storybook/react-vite'
import { createRef } from 'react'
import type { ChatProject } from '@/lib/backend/projects'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import type { Conversation } from '@/types/chat'
import { ChatHeader } from './ChatHeader'

const LONG =
  'Investigate why the nightly release smoke test keeps timing out on every second run'

const project = {
  id: 'p',
  name: 'iii-hq-workers',
  color: 'blue',
  folders: ['/w'],
} as ChatProject
const longProject: ChatProject = {
  ...project,
  name: 'customer-portal-frontend-and-everything-behind-it',
}

const chat = (over: Partial<Conversation> = {}): Conversation => ({
  id: 'here',
  title: 'Read the failing tests',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...over,
})
const from = (kind: string, name?: string) => ({
  sessionMetadata: { started_by: { kind, worker: 'cron', name } },
})

const ROWS: {
  conversation: Conversation
  project?: ChatProject
  aside?: string
}[] = [
  { conversation: chat(), project },
  { conversation: chat({ parentId: 'parent' }), project },
  { conversation: chat({ forkedFrom: 'parent' }) },
  { conversation: chat() },
  { conversation: chat({ parentId: 'long' }), project },
  {
    conversation: chat({ parentId: 'long', title: LONG }),
    project: longProject,
  },
  { conversation: chat(), project, aside: 'Read-only' },
  { conversation: chat(from('schedule', 'Morning check')), project },
  { conversation: chat({ title: LONG, ...from('schedule', LONG) }), project },
  { conversation: chat({ parentId: 'rtl', title: 'إصلاح خطأ تسجيل الدخول' }) },
]

const meta: Meta<typeof ChatHeader> = {
  title: 'Chat/ChatHeader',
  component: ChatHeader,
  beforeEach: () => {
    publishLiveMentionViews(
      'session',
      chatMentionViews([
        { id: 'parent', title: 'Plan the release' },
        { id: 'long', title: LONG },
        { id: 'rtl', title: 'خطة الإصدار' },
      ]),
    )
    return () => publishLiveMentionViews('session', new Map())
  },
}
export default meta

const rows = (width: string) => (
  <div className={`flex flex-col gap-4 p-4 ${width}`}>
    {ROWS.map((row, index) => (
      // biome-ignore lint/suspicious/noArrayIndexKey: a fixed list.
      <div key={index} className="flex min-w-0">
        <ChatHeader
          conversation={row.conversation}
          title={row.conversation.title}
          project={row.project ?? null}
          aside={row.aside}
          onNewChatInProject={() => {}}
          onOpenDetails={() => {}}
          titleRef={createRef()}
        />
      </div>
    ))}
  </div>
)

export const Wide: StoryObj<typeof ChatHeader> = {
  render: () => rows('w-full'),
}
/** The room a phone leaves beside the header's buttons. */
export const Narrow: StoryObj<typeof ChatHeader> = {
  render: () => rows('w-64'),
}
