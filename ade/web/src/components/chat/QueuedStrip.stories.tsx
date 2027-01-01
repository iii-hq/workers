import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import './conversation-design.css'
import { QueuedStrip } from './QueuedStrip'

const ROWS = [
  { id: 'q1', text: 'Can you run the task for 2 min and report back' },
  { id: 'q2', text: 'Review the changes and fix the bugs' },
]

/** The end of a chat: a sent message, and those that wait behind it. */
const meta = {
  title: 'Chat/QueuedStrip',
  component: QueuedStrip,
  args: {
    rows: ROWS,
    draining: false,
    canEdit: () => true,
    canRemove: () => true,
    canMove: () => true,
    onEdit: fn(),
    onRemove: fn(),
    onMove: fn(),
  },
  decorators: [
    (Story) => (
      <div className="chat-message-stack mx-auto flex w-[720px] flex-col gap-y-8 p-8 font-inter">
        <div className="chat-user-row">
          <div className="chat-user-bubble-wrap">
            <div className="chat-user-bubble chat-prose">
              Start with the tests
            </div>
          </div>
        </div>
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof QueuedStrip>

export default meta
type Story = StoryObj<typeof meta>

export const Queued: Story = {}

/** Each with a turn of its own, and what that runs on. */
export const Models: Story = {
  args: {
    rows: [
      { ...ROWS[0], model: 'Opus 5.6 · High' },
      { ...ROWS[1], model: 'GPT-6 Astra', held: true },
    ],
  },
}

export const Editing: Story = {
  args: { rows: [{ ...ROWS[0], editing: true }, ROWS[1]] },
}

/** The first two, and a button for the rest. */
export const Many: Story = {
  args: {
    rows: Array.from({ length: 6 }, (_, i) => ({
      id: `q${i}`,
      text: `Step ${i + 1}`,
    })),
    canSendNow: () => true,
    onSendNow: fn(),
  },
}

/** After a restart: nothing goes out until Resume, or the next message. */
export const Paused: Story = {
  args: { rows: ROWS.map((row) => ({ ...row, held: true })), onResume: fn() },
}

export const Resuming: Story = {
  args: { ...Paused.args, resuming: true },
}

export const SomePaused: Story = {
  args: { ...Paused.args, rows: [{ ...ROWS[0], held: true }, ROWS[1]] },
}

export const Delivering: Story = { args: { draining: true } }
