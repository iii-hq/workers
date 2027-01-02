import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import type { Conversation } from '@/types/chat'
import { deriveLineage } from './lineage-tree'
import { ThreadRelationshipsPanel } from './ThreadRelationshipsControl'

const chat = (
  id: string,
  title: string,
  patch: Partial<Conversation> = {},
): Conversation => ({
  id,
  title,
  model: null,
  parentId: 'main',
  status: 'working',
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...patch,
})
const helpers = [
  chat('question', 'Which release should I check?', {
    status: 'done',
    statusReason: 'awaiting answer',
  }),
  chat('review', 'Review the login flow'),
  chat('tests', 'Run the regression tests', { parentId: 'review' }),
  chat('docs', 'Check the setup instructions', { parentId: 'tests' }),
  chat('done', 'Check the links', { parentId: 'review', status: 'done' }),
]

const meta = {
  title: 'Chat/Related chats',
  component: ThreadRelationshipsPanel,
  parameters: { layout: 'fullscreen' },
  args: {
    lineage: deriveLineage({
      conversation: chat('main', 'Fix login bug', { parentId: undefined }),
      conversations: helpers,
      connectionState: 'connected',
    }),
    onOpenConversation: fn(),
  },
  decorators: [
    (Story) => (
      <div className="mx-auto w-full max-w-96 p-4">
        <div className="rounded-lg border border-card-edge bg-card p-1.5">
          <Story />
        </div>
      </div>
    ),
  ],
  beforeEach: () => {
    publishLiveMentionViews('session', chatMentionViews(helpers))
    return () => publishLiveMentionViews('session', new Map())
  },
} satisfies Meta<typeof ThreadRelationshipsPanel>
export default meta

export const FiveHelpers: StoryObj<typeof meta> = {}
