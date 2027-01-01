import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import { backgroundItems } from '@/stories/fixtures/background-fixtures'
import { RunningNow } from './RunningNow'
import { WorkTray } from './WorkTray'

const NOW = Date.now()
const items = backgroundItems(NOW)

/* What runs now, behind the composer (acp-agents §3), the Acme demo: a
   dev server and a watched test run, a deploy log monitor, and what ended in
   the last minute. */
const meta = {
  title: 'Chat/Background/RunningNow',
  component: RunningNow,
  parameters: { layout: 'padded' },
  decorators: [
    (Story) => (
      <div className="mx-auto flex min-h-[34rem] max-w-2xl flex-col justify-end">
        <WorkTray>
          <Story />
        </WorkTray>
        <div className="h-24 rounded-xl bg-card ring-1 ring-card-edge" />
      </div>
    ),
  ],
  args: {
    items: [items.dev, items.tests, items.deploy],
    now: NOW,
    onOpen: fn(),
    onStop: fn(),
    stopError: (_id: string): string | undefined => undefined,
  },
} satisfies Meta<typeof RunningNow>

export default meta
type Story = StoryObj<typeof meta>

/** Closed: what runs, counted, and the oldest one's clock. */
export const Closed: Story = {}

/** Open: the rows, each with its command, its clock and its last line. */
export const Open: Story = { args: { defaultOpen: true } }

/** One asked to stop: "Stopping" until the agent ends it. */
export const Stopping: Story = {
  args: {
    defaultOpen: true,
    items: [{ ...items.dev, state: 'stopping' }, items.tests, items.deploy],
  },
}

/** The agent refused to stop one: the row says why. */
export const StopRefused: Story = {
  args: {
    defaultOpen: true,
    items: [items.dev, items.tests],
    stopError: (id: string) =>
      id === items.tests.id
        ? 'the agent could not take a message: its turn ended'
        : undefined,
  },
}

/** What ended in the last minute stays: exited 1, exited 0, stopped, lost. */
export const Ended: Story = {
  args: {
    defaultOpen: true,
    items: [
      items.dev,
      items.build,
      items.lint,
      items.tail,
      items.deploy,
      items.queue,
    ],
  },
}

/** Nothing runs and the list is closed: no row at all. */
export const NothingRunning: Story = {
  args: { items: [items.lint] },
}
