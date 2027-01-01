import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import './conversation-design.css'
import { QueuedStrip } from './QueuedStrip'

const ROWS = [
  { id: 'q1', text: 'Can you run the task for 2 min and report back' },
  { id: 'q2', text: 'Review the changes and fix the bugs' },
]

/** The queue over the composer's field. */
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
    hint: 'browse',
  },
  decorators: [
    (Story) => (
      <div className="mx-auto w-[760px] p-8 font-inter">
        <Story />
        <div className="composer-shell relative">
          <div className="composer-tray flex min-w-0 items-center gap-2 px-2 text-sm text-ink-faint">
            template
          </div>
          <div className="composer-card relative h-28" />
        </div>
      </div>
    ),
  ],
} satisfies Meta<typeof QueuedStrip>

export default meta
type Story = StoryObj<typeof meta>

export const Queued: Story = {}

export const Editing: Story = {
  args: {
    editing: 'Write the changelog entry for the new limits',
    hint: 'editing',
  },
}

export const Delivering: Story = { args: { draining: true, hint: null } }
