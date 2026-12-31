import type { Meta, StoryObj } from '@storybook/react-vite'
import { useState } from 'react'
import { useArgs } from 'storybook/preview-api'
import { fn } from 'storybook/test'
import type { AgentEntry } from '@/lib/backend/directory-prompts'
import type { ProjectColor } from '@/lib/backend/projects'
import type { FileHit } from '@/lib/file-search'
import { STATIC_FUNCTIONS } from '@/lib/functions'
import type { HarnessCatalog, HarnessEntry } from '@/lib/harnesses'
import {
  DATA_ARG_TYPES,
  type DataCase,
  DataToggle,
} from '@/stories/break-ui/DataToggle'
import type {
  AgentProfileSnapshot,
  ModelId,
  ModelOption,
  ThinkingLevel,
} from '@/types/chat'
import { AgentProfilePicker } from './AgentProfilePicker'
import { Composer } from './Composer'
import type { SystemPromptState } from './system-prompt-selection'

/* break-ui stress harness for the composer tray and toolbar chips (Storybook
   only): the folder chip, the harness chip, the agent picker's label and the
   model picker's trigger. The branch chip is the IDE worker's and is not
   fed here. Every value goes in through the props ChatView passes. */

const HARNESS_CAPS = {
  model: true,
  effort: true,
  profiles: true,
  attachments: true,
  compact: true,
  stop: true,
  switch_from: false,
  switch_to: false,
  background: false,
}

function harness(
  id: string,
  name: string,
  extra: Partial<HarnessEntry> = {},
): HarnessEntry {
  return {
    id,
    name,
    description: '',
    worker: id,
    state: 'ready',
    capabilities: HARNESS_CAPS,
    ...extra,
  }
}

const III = harness('iii', 'iii', { worker: 'harness' })

function agent(id: string, name: string): AgentEntry {
  return {
    id,
    name,
    description: 'Use for general questions and development tasks.',
    logo: null,
    icon: 'agent',
    model: null,
    skill_count: 0,
    modified_at: '2026-11-01T00:00:00Z',
  }
}

const PROMPT: SystemPromptState = {
  choice: 'default',
  strategy: 'enrich',
  namedBody: '',
  customText: '',
  addons: [],
}

interface ComposerCase {
  workingDir: string | null
  projectColor?: ProjectColor
  models: ModelOption[]
  model: ModelId
  thinkingLevel: ThinkingLevel
  speed?: string
  harnesses: HarnessCatalog
  harnessId: string
  agents: AgentEntry[]
  agentProfile?: AgentProfileSnapshot
}

const DEMO: ComposerCase = {
  workingDir: '/workspace/workers',
  projectColor: 'blue',
  models: [
    {
      id: 'anthropic::claude-opus-4-7',
      label: 'claude opus 4.7',
      contextWindow: 1_000_000,
      supportsThinking: true,
    },
    {
      id: 'openai::gpt-5',
      label: 'gpt-5',
      contextWindow: 400_000,
      supportsThinking: true,
    },
  ],
  model: 'anthropic::claude-opus-4-7',
  thinkingLevel: 'default',
  harnesses: {
    default: 'iii',
    harnesses: [III, harness('acp-claude', 'Claude Code')],
  },
  harnessId: 'iii',
  agents: [agent('default', 'Default')],
  agentProfile: { id: 'default', name: 'Default', icon: 'agent' },
}

/* The worst a real setup produces at once: a cloned repo whose folder name
   is one 57-character word, the longest ACP registry harness name
   (acp-client/README.md), an agent whose display name has no limit
   (only its id is capped, at 64), and an OpenRouter model whose lowercased
   display name (catalogRowsToModelOptions) runs on with an effort and a
   speed beside it. */
const WORST: ComposerCase = {
  workingDir:
    '/Users/aleksandra.wisniewska-kowalczyk/Projects/northwind-industries-holdings-customer-onboarding-service',
  projectColor: 'rose',
  models: [
    {
      id: 'openrouter::qwen/qwen3-coder-480b-a35b-instruct',
      label: 'qwen: qwen3 coder 480b a35b instruct (exacto)',
      contextWindow: 262_144,
      supportsThinking: true,
      reasoningEfforts: [
        { effort: 'low', description: 'quick reasoning for routine tasks' },
        { effort: 'medium', description: 'balanced reasoning and latency' },
        { effort: 'high', description: 'deeper reasoning for complex tasks' },
        { effort: 'xhigh', description: 'extended reasoning for hard tasks' },
      ],
      speeds: [{ speed: 'fast', description: 'Higher price, faster output' }],
    },
    {
      id: 'claude-code::claude-code/claude-sonnet-5',
      label: 'claude sonnet 5',
      contextWindow: 1_000_000,
      supportsThinking: true,
    },
  ],
  model: 'openrouter::qwen/qwen3-coder-480b-a35b-instruct',
  thinkingLevel: 'xhigh',
  speed: 'fast',
  harnesses: {
    default: 'iii',
    harnesses: [
      III,
      harness('acp-codebuddy', 'Codebuddy Code'),
      harness('acp-claude', 'Claude Code', {
        state: 'sign_in',
        detail: 'Run claude login on this computer',
      }),
    ],
  },
  harnessId: 'acp-codebuddy',
  agents: [
    agent('default', 'Default'),
    agent(
      'kanban-ticket-triage-and-release-notes',
      'Kanban Ticket Triage & Release Notes Writer',
    ),
  ],
  agentProfile: {
    id: 'kanban-ticket-triage-and-release-notes',
    name: 'Kanban Ticket Triage & Release Notes Writer',
    icon: 'docs',
  },
}

/* Nothing chosen yet, nothing to choose: no folder, no provider, no agent. */
const EMPTY: ComposerCase = {
  workingDir: null,
  models: [],
  model: 'anthropic::claude-opus-4-7',
  thinkingLevel: 'default',
  harnesses: { default: 'iii', harnesses: [III] },
  harnessId: 'iii',
  agents: [],
}

/* One of everything, with the shortest real values: a one-letter folder,
   a two-letter model label, iii alone. */
const ONE: ComposerCase = {
  workingDir: '/srv/x',
  models: [
    {
      id: 'xai::grok-4',
      label: 'grok 4',
      contextWindow: 256_000,
      supportsThinking: false,
    },
  ],
  model: 'xai::grok-4',
  thinkingLevel: 'default',
  harnesses: { default: 'iii', harnesses: [III] },
  harnessId: 'iii',
  agents: [agent('jo', 'Jo')],
  agentProfile: { id: 'jo', name: 'Jo', icon: 'agent' },
}

const CASES: Record<'demo' | 'worst' | 'empty' | 'one', ComposerCase> = {
  demo: DEMO,
  worst: WORST,
  empty: EMPTY,
  one: ONE,
}

async function noFiles(): Promise<FileHit[]> {
  return []
}

function ComposerCaseView({ c }: { c: ComposerCase }) {
  const [model, setModel] = useState<ModelId>(c.model)
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel>(
    c.thinkingLevel,
  )
  const [speed, setSpeed] = useState(c.speed ?? 'standard')
  const [workingDir, setWorkingDir] = useState(c.workingDir)
  const [harnessId, setHarnessId] = useState(c.harnessId)
  const [profile, setProfile] = useState(c.agentProfile)
  return (
    <Composer
      model={model}
      modelOptions={c.models}
      functionEntries={STATIC_FUNCTIONS}
      searchFiles={noFiles}
      permissionMode="manual"
      thinkingLevel={thinkingLevel}
      speed={speed}
      onSpeedChange={setSpeed}
      showWorkingDir
      workingDir={workingDir}
      projectColor={c.projectColor}
      onThinkingLevelChange={setThinkingLevel}
      onModelChange={setModel}
      onWorkingDirChange={setWorkingDir}
      onPermissionModeChange={fn()}
      onSubmit={fn()}
      onStop={fn()}
      harness={harnessId}
      harnessChoice={{
        entries: c.harnesses.harnesses,
        reasonFor: () => null,
        note: null,
        onPick: (entry, picked) => {
          setHarnessId(entry.id)
          if (picked) setModel(picked)
          return { asks: false }
        },
        onOpen: () => {},
      }}
      agentPicker={() => (
        <AgentProfilePicker
          systemPrompt={PROMPT}
          onSystemPromptChange={() => {}}
          agentEntries={c.agents}
          agentProfile={profile}
          onAgentProfileChange={setProfile}
          kitUpdates={[]}
        />
      )}
    />
  )
}

type ComposerData = 'demo' | 'worst' | 'empty' | 'one'

interface Args {
  data: DataCase
  width: number
  /** Run the case's chat on another harness from its catalogue. */
  harness?: string
}

function ComposerFrame({ data, width, harness }: Args) {
  const key: ComposerData = data in CASES ? (data as ComposerData) : 'worst'
  const c = harness ? { ...CASES[key], harnessId: harness } : CASES[key]
  return (
    <div className="flex h-[640px] items-end">
      <div style={{ width }}>
        {/* A new case is a fresh chat: remount so local state starts over. */}
        <ComposerCaseView key={`${key}:${c.harnessId}`} c={c} />
      </div>
    </div>
  )
}

const COMPOSER_CASES: DataCase[] = ['demo', 'worst', 'empty', 'one']

const meta = {
  title: 'Chat/Composer/Worst case',
  parameters: { layout: 'padded' },
  args: { data: 'demo', width: 760 },
  argTypes: {
    data: { ...DATA_ARG_TYPES.data, options: COMPOSER_CASES },
    width: { control: { type: 'range', min: 320, max: 1200, step: 10 } },
  },
  render: (args) => <ComposerFrame {...(args as Args)} />,
} satisfies Meta<Args>

export default meta
type Story = StoryObj<typeof meta>

/** Flip Demo data / Worst case / Empty / One at the bottom. */
export const Toggle: Story = {
  render: function Render(args) {
    const [, updateArgs] = useArgs<Args>()
    return (
      <>
        <ComposerFrame {...args} />
        <DataToggle
          value={args.data}
          cases={COMPOSER_CASES}
          onChange={(data) => updateArgs({ data })}
        />
      </>
    )
  },
}

export const Demo: Story = { args: { data: 'demo' } }
export const WorstCase: Story = { args: { data: 'worst' } }
export const Empty: Story = { args: { data: 'empty' } }
export const One: Story = { args: { data: 'one' } }
/** The demo on the most common other harness: does a phone row still fit? */
export const DemoOnClaudeCode: Story = {
  name: 'Demo on Claude Code',
  args: { data: 'demo', harness: 'acp-claude' },
}
