import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import {
  backgroundItems,
  deployEvents,
} from '@/stories/fixtures/background-fixtures'
import { BackgroundCallLine } from './BackgroundCallLine'
import { MonitorCard } from './MonitorCard'

const NOW = Date.now()
const items = backgroundItems(NOW)
const events = deployEvents(NOW)

/* The card under a Monitor call (acp-agents §4) and the line of a call that
   started a shell (§3.4), the Acme demo. */
const meta = {
  title: 'Chat/Background/MonitorCard',
  component: MonitorCard,
  parameters: { layout: 'padded' },
  decorators: [
    (Story) => (
      <div className="mx-auto max-w-2xl">
        <Story />
      </div>
    ),
  ],
  args: {
    item: items.deploy,
    events,
    now: NOW,
    onOpen: fn(),
    onStop: fn(),
  },
} satisfies Meta<typeof MonitorCard>

export default meta
type Story = StoryObj<typeof meta>

/** Live: its last events, Open and Stop. */
export const Live: Story = {}

/** Stop asked. */
export const Stopping: Story = {
  args: { item: { ...items.deploy, state: 'stopping' } },
}

/** Ended: folded to one line, how it ended and its last event. */
export const Ended: Story = {
  args: {
    item: {
      ...items.deploy,
      state: 'exited',
      exitCode: 0,
      endedAtMs: NOW - 20_000,
    },
  },
}

/** The lines of shell calls: running, stopping, exited 0 and 1, stopped, lost. */
export const ShellLines: Story = {
  render: () => (
    <div className="flex flex-col items-start gap-2">
      {[
        items.dev,
        { ...items.tests, state: 'stopping' as const },
        items.lint,
        items.build,
        items.tail,
        { ...items.tail, id: 'lost', n: 6, state: 'lost' as const },
      ].map((item) => (
        <BackgroundCallLine
          key={item.id}
          item={item}
          action="Show its output"
          onOpen={fn()}
        />
      ))}
    </div>
  ),
}
