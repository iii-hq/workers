import type { Meta, StoryObj } from '@storybook/react-vite'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import type { MessageSender } from '@/lib/sessions/sender'
import type { Message } from '@/types/chat'
import { MessageList } from '../MessageList'

const sent = (
  id: string,
  content: string,
  sender?: MessageSender,
): Message => ({ id, role: 'user', content, sender, createdAt: 1 })

const messages: Message[] = [
  sent('own', 'Keep the release moving, please.'),
  sent('chat', 'Tests are green, the branch is ready for you.', {
    kind: 'session',
    sessionId: 's_login',
  }),
  sent('schedule', 'Which reviews wait for me today?', {
    kind: 'schedule',
    worker: 'cron',
    name: 'Morning overview of open reviews',
    id: 's1',
  }),
  sent('workflow', 'Write the notes for this release.', {
    kind: 'workflow',
    worker: 'workflow',
  }),
  sent('worker', 'Three new messages in the channel.', {
    kind: 'worker',
    worker: 'slack',
    name: 'digest',
  }),
  sent('unknown', 'Something this console has no name for.', {
    kind: 'unknown',
  }),
]

const meta: Meta<typeof MessageList> = {
  title: 'Chat/Messages no person sent',
  component: MessageList,
  beforeEach: () => {
    publishLiveMentionViews(
      'session',
      chatMentionViews([{ id: 's_login', title: 'Fix login bug' }]),
    )
    return () => publishLiveMentionViews('session', new Map())
  },
}
export default meta

/** A person's own message, then another chat's, a schedule's, a workflow's, a worker's and an unknown one's. */
export const EachKind: StoryObj<typeof MessageList> = {
  render: () => (
    <div className="flex h-110 w-180 max-w-full flex-col bg-background">
      <MessageList messages={messages} sessionId="here" />
    </div>
  ),
}
