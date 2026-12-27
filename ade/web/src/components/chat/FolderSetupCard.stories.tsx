import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import type { FolderSetup } from '@/lib/folder-setup'
import { FolderSetupCard } from './FolderSetupCard'

const now = Date.now()
const running: FolderSetup = {
  id: 'chat',
  revision: 1,
  phase: 'running',
  startedAt: now - 4_200,
  branch: 'chat-3f9a1c20',
  base: 'origin/main',
  path: '/home/ada/projects/notes.chat-3f9a1c20',
  steps: [
    {
      id: 'fetch',
      label: 'Fetch base branch',
      status: 'done',
      startedAt: now - 4_200,
      endedAt: now - 2_900,
      detail: 'origin/main',
    },
    {
      id: 'checkout',
      label: 'Check out files',
      status: 'running',
      startedAt: now - 2_900,
      percent: 43,
    },
  ],
}
const ended = { startedAt: now - 9_000, endedAt: now - 1_000 }

const meta = {
  title: 'Chat/FolderSetupCard',
  component: FolderSetupCard,
  args: {
    setup: running,
    onCancel: fn(),
    onWorkLocally: fn(),
    onTryAgain: fn(),
  },
  parameters: { layout: 'padded' },
} satisfies Meta<typeof FolderSetupCard>
export default meta
type Story = StoryObj<typeof meta>

export const Running: Story = {}

export const Starting: Story = {
  args: {
    setup: {
      ...running,
      steps: running.steps.map(({ id, label }, at) => ({
        id,
        label,
        status: at === 0 ? 'running' : 'pending',
        startedAt: at === 0 ? now : undefined,
      })),
    },
  },
}

export const Done: Story = {
  args: {
    setup: {
      ...running,
      ...ended,
      phase: 'done',
      steps: running.steps.map((step, at) => ({
        ...step,
        startedAt: now - [9_000, 7_700][at],
        endedAt: now - [7_700, 1_000][at],
        status: 'done',
        percent: undefined,
      })),
    },
  },
}

export const RemoteNotReached: Story = {
  args: {
    setup: {
      ...running,
      steps: [
        { ...running.steps[0], status: 'warning', detail: 'not the newest' },
        running.steps[1],
      ],
    },
  },
}

export const Failed: Story = {
  args: {
    setup: {
      ...running,
      ...ended,
      phase: 'failed',
      steps: [
        running.steps[0],
        { ...running.steps[1], status: 'failed', percent: undefined },
      ],
      error: 'git worktree add failed: fatal: no space left on device',
    },
  },
}

/** Everything at once, for a look at it. */
export const AllStates: Story = {
  render: () => (
    <div className="flex flex-col gap-6">
      {[Running, RemoteNotReached, Done, Failed].map((story, at) => (
        <FolderSetupCard
          // biome-ignore lint/suspicious/noArrayIndexKey: a fixed list.
          key={at}
          setup={story.args?.setup ?? running}
          onCancel={fn()}
          onWorkLocally={fn()}
          onTryAgain={fn()}
        />
      ))}
    </div>
  ),
}

export const Phone: Story = {
  ...AllStates,
  globals: { viewport: { value: 'mobile1' } },
}
