import type { Meta, StoryObj } from '@storybook/react-vite'
import type { Conversation } from '@/types/chat'
import { ReadOnlyNote } from './ReadOnlyNote'

function chat(id: string, extra: Partial<Conversation> = {}): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    ...extra,
  }
}

const child = chat('child', {
  title: 'Look into the tests',
  parentId: 'parent',
  sessionMetadata: { read_only: true },
})

const meta = {
  title: 'Chat/ReadOnlyNote',
  component: ReadOnlyNote,
  args: {
    conversation: child,
    chats: [chat('parent', { title: 'Fix login' })],
  },
} satisfies Meta<typeof ReadOnlyNote>

export default meta
type Story = StoryObj<typeof meta>

export const Subagent: Story = {}

export const LongNameOnAPhone: Story = {
  args: {
    chats: [
      chat('parent', {
        title:
          'Fix the login form that forgets the address after a wrong password',
      }),
    ],
  },
  decorators: [
    (Story) => (
      <div className="w-80 px-3">
        <Story />
      </div>
    ),
  ],
}

export const NotASubagent: Story = {
  args: {
    conversation: chat('alone', { sessionMetadata: { read_only: true } }),
    chats: [],
  },
}
