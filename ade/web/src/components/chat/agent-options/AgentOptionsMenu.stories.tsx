import type { Meta, StoryObj } from '@storybook/react-vite'
import { useState } from 'react'
import type { AgentOptionsView } from '@/lib/backend/acp-options'
import { AgentOptionsMenu } from './AgentOptionsMenu'
import { AgentOptionsPanel } from './AgentOptionsPanel'
import type { AgentOptionsHandle } from './use-agent-options'

const CODEX: AgentOptionsView = {
  rev: 1,
  options: [
    {
      id: 'mode',
      name: 'Mode',
      description: null,
      type: 'select',
      permission: true,
      value: 'agent',
      values: [
        {
          value: 'read-only',
          name: 'Read Only',
          description: 'Reads files; asks before it edits or runs anything.',
        },
        {
          value: 'workspace-write',
          name: 'Workspace',
          description: 'Edits files and runs commands in the workspace.',
        },
        {
          value: 'agent',
          name: 'Auto review',
          description: 'Works in the workspace; a reviewer checks the rest.',
        },
        {
          value: 'agent-full-access',
          name: 'Full Access',
          description: 'Edits files and runs commands anywhere, online too.',
        },
      ],
    },
    {
      id: 'collaboration_mode',
      name: 'Collaboration mode',
      description: null,
      type: 'select',
      permission: true,
      value: 'plan',
      values: [
        { value: 'default', name: 'Default', description: null },
        {
          value: 'plan',
          name: 'Plan',
          description: 'Writes a plan and asks before it acts.',
        },
      ],
    },
    {
      id: 'fast-mode',
      name: 'Fast mode',
      description: 'Answers sooner, at a higher price.',
      type: 'boolean',
      permission: false,
      value: false,
      values: [],
    },
  ],
  chosen: true,
  asks: true,
  autoAllow: 'chat',
  modeFollows: false,
  rulesFollow: false,
}

/** A handle that applies picks at once, so the story can be clicked through. */
function useStoryOptions(
  initial: AgentOptionsView,
  error: string | null,
): AgentOptionsHandle {
  const [view, setView] = useState(initial)
  return {
    view,
    error,
    refresh: () => {},
    pick: (id, value) =>
      setView((shown) => ({
        ...shown,
        chosen: true,
        asks:
          shown.asks || shown.options.some((o) => o.id === id && o.permission),
        options: shown.options.map((o) => (o.id === id ? { ...o, value } : o)),
      })),
    reset: () => setView({ ...initial, chosen: false, asks: false }),
  }
}

function Menu({
  running,
  error = null,
}: {
  running: boolean
  error?: string | null
}) {
  const options = useStoryOptions(CODEX, error)
  return (
    <div className="flex h-[36rem] items-end p-4">
      <AgentOptionsMenu
        options={options}
        running={running}
        permissionMode="manual"
      />
    </div>
  )
}

function Panel({ running }: { running: boolean }) {
  const options = useStoryOptions(CODEX, null)
  return (
    <div className="max-w-115 py-4">
      <AgentOptionsPanel
        options={options}
        running={running}
        permissionMode="manual"
      />
    </div>
  )
}

const meta = {
  title: 'Chat/AgentOptionsMenu',
  component: Menu,
  args: { running: false },
} satisfies Meta<typeof Menu>

export default meta
type Story = StoryObj<typeof meta>

export const Desktop: Story = {}

export const DuringATurn: Story = { args: { running: true } }

/** The agent refused the last pick: the pill turns to the alert tone. */
export const Refused: Story = {
  args: { error: 'The agent does not offer the mode "Full Access" here.' },
}

export const Phone: Story = {
  render: (args) => <Panel {...args} />,
  parameters: { viewport: { defaultViewport: 'mobile1' } },
}
