import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import {
  backgroundItems,
  DEV_OUTPUT,
  deployEvents,
  readFrom,
  useLiveShell,
} from '@/stories/fixtures/background-fixtures'
import {
  BackgroundItemView,
  type BackgroundItemViewProps,
} from './BackgroundItemView'

const NOW = Date.now()
const items = backgroundItems(NOW)

/** A dev server still printing a line every 1.5 s. */
function LiveShell(props: BackgroundItemViewProps) {
  const live = useLiveShell(items.dev)
  return (
    <BackgroundItemView
      {...props}
      item={live.item}
      readShell={live.readShell}
    />
  )
}

/* A shell's output and a monitor's events (acp-agents §3.3, §4), opened from
   the tray, a chip or a monitor card: a dialog here, a sheet on a phone. */
const meta = {
  title: 'Chat/Background/BackgroundItemView',
  component: BackgroundItemView,
  parameters: { layout: 'fullscreen' },
  args: {
    item: items.dev,
    now: NOW,
    events: [],
    onStop: fn(),
    onClose: fn(),
    onShowInTranscript: fn(),
    readShell: readFrom(DEV_OUTPUT),
  },
} satisfies Meta<typeof BackgroundItemView>

export default meta
type Story = StoryObj<typeof meta>

/** A running shell, live: its output grows as the server prints. */
export const ShellLive: Story = { render: (args) => <LiveShell {...args} /> }

/** Stop asked: "Stopping…" until the agent ends it. */
export const ShellStopping: Story = {
  args: { item: { ...items.dev, state: 'stopping' } },
}

/** A build that exited 1. */
export const ShellExited: Story = {
  args: {
    item: items.build,
    readShell: readFrom(
      [
        '#1 [internal] load build definition from Dockerfile',
        '#7 [builder 3/6] RUN npm ci',
        '#7 12.40 npm ERR! code ERESOLVE',
        '#7 12.41 npm ERR! could not resolve dependency peer zod@^4',
        'ERROR: failed to solve: npm ci exited 1',
        '',
      ].join('\n'),
    ),
  },
}

/** Its output is gone: the worker restarted after it began. */
export const ShellLost: Story = {
  args: {
    item: { ...items.tail, state: 'lost', endedAtMs: undefined },
    readShell: async () => {
      throw { code: 'handler_error', message: 'its output file is gone' }
    },
  },
}

/** A monitor's whole feed: the filter, stderr lines in amber. */
export const MonitorFeed: Story = {
  args: { item: items.deploy, events: deployEvents(NOW) },
}
