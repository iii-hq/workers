import type { Meta, StoryObj } from '@storybook/react-vite'
import { useState } from 'react'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import type { ProviderListEntry } from '@/lib/models-catalog'
import {
  arrangeModels,
  listedIn,
  type PinnedModel,
  pinnedModelsFor,
  toggleStar,
} from '@/lib/pinned-models'
import {
  type ProviderAccounts,
  ProviderAccountsProvider,
} from '@/lib/provider-accounts'
import type { RegistryWorker } from '@/lib/workers-registry'
import type { ModelId, ModelOption, ThinkingLevel } from '@/types/chat'
import { AddProviderPanel } from './AddProviderPanel'
import { ModelPicker, ModelPickerPanel } from './ModelPicker'
import { PinnedModelMenu } from './PinnedModelMenu'
import { ReasoningEffortSlider } from './ReasoningEffortSlider'

/* Two real marks (Simple Icons, CC0) so the rail shows worker-declared SVGs
   next to the initial-letter fallback the other providers get. */
const ANTHROPIC_MARK =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M17.3041 3.541h-3.6718l6.696 16.918H24Zm-10.6082 0L0 20.459h3.7442l1.3693-3.5527h7.0052l1.3693 3.5528h3.7442L10.5363 3.5409Zm-.3712 10.2232 2.2914-5.9456 2.2914 5.9456Z"/></svg>'
/* The two GPT routes ship their own marks (`provider-openai/assets`,
   `provider-openai-codex/assets`); the menu must read them as two. */
const OPENAI_MARK =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><!-- Simple Icons 16.29.0 (CC0 1.0) — https://simpleicons.org --><path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z"/></svg>'
const CODEX_MARK =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" fill-rule="evenodd" aria-hidden="true"><!-- @lobehub/icons-static-svg 1.94.0 (MIT, © LobeHub) — https://github.com/lobehub/lobe-icons --><path clip-rule="evenodd" d="M8.086.457a6.105 6.105 0 013.046-.415c1.333.153 2.521.72 3.564 1.7a.117.117 0 00.107.029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a5.655 5.655 0 01-.18 1.631.167.167 0 00.04.155 5.982 5.982 0 011.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a6.063 6.063 0 01-2.934 1.851.162.162 0 00-.108.102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a.145.145 0 00-.14-.032c-.518.167-1.04.191-1.604.185a5.924 5.924 0 01-2.595-.622 6.058 6.058 0 01-2.146-1.781c-.203-.269-.404-.522-.551-.821a7.74 7.74 0 01-.495-1.283 6.11 6.11 0 01-.017-3.064.166.166 0 00.008-.074.115.115 0 00-.037-.064 5.958 5.958 0 01-1.38-2.202 5.196 5.196 0 01-.333-1.589 6.915 6.915 0 01.188-2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a.129.129 0 00.087-.087A6.016 6.016 0 015.635 2.31C6.315 1.464 7.132.846 8.086.457zm-.804 7.85a.848.848 0 00-1.473.842l1.694 2.965-1.688 2.848a.849.849 0 001.46.864l1.94-3.272a.849.849 0 00.007-.854l-1.94-3.393zm5.446 6.24a.849.849 0 000 1.695h4.848a.849.849 0 000-1.696h-4.848z"></path></svg>'
const OPENCODE_MARK =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M22 24H2V0h20zM17 4.8H7v14.4h10z"/></svg>'

const PROVIDERS: ProviderListEntry[] = [
  {
    id: 'anthropic',
    display_name: 'Anthropic',
    supports_model_listing: true,
    credential_env_var: 'ANTHROPIC_API_KEY',
    configured: true,
    available: true,
    icon_svg: ANTHROPIC_MARK,
  },
  {
    id: 'openai',
    display_name: 'OpenAI',
    supports_model_listing: true,
    credential_env_var: 'OPENAI_API_KEY',
    configured: true,
    available: true,
    icon_svg: OPENAI_MARK,
  },
  {
    id: 'openai-codex',
    display_name: 'OpenAI Codex',
    supports_model_listing: true,
    configured: true,
    available: true,
    icon_svg: CODEX_MARK,
  },
  {
    id: 'claude-code',
    display_name: 'Claude (subscription)',
    supports_model_listing: true,
    configured: true,
    available: true,
  },
  {
    id: 'opencode_go',
    display_name: 'OpenCode Go',
    supports_model_listing: true,
    credential_env_var: 'OPENCODE_API_KEY',
    configured: true,
    available: true,
    icon_svg: OPENCODE_MARK,
  },
  {
    id: 'xai',
    display_name: 'xAI',
    supports_model_listing: true,
    credential_env_var: 'XAI_API_KEY',
    configured: false,
    available: true,
  },
  {
    id: 'deepseek',
    display_name: 'DeepSeek',
    supports_model_listing: true,
    credential_env_var: 'DEEPSEEK_API_KEY',
    configured: true,
    available: false,
  },
]

const EFFORTS = [
  { effort: 'minimal', description: 'minimal reasoning overhead' },
  { effort: 'low', description: 'quick reasoning for routine tasks' },
  { effort: 'medium', description: 'balanced reasoning and latency' },
  { effort: 'high', description: 'deeper reasoning for complex tasks' },
  { effort: 'xhigh', description: 'extended reasoning for hard tasks' },
]

const OPTIONS: ModelOption[] = [
  {
    id: 'anthropic::claude-opus-4-7',
    label: 'claude opus 4.7',
    supportsThinking: true,
  },
  {
    id: 'anthropic::claude-sonnet-4-6',
    label: 'claude sonnet 4.6',
    supportsThinking: true,
  },
  {
    id: 'anthropic::claude-haiku-4-5',
    label: 'claude haiku 4.5',
    supportsThinking: false,
  },
  {
    id: 'openai::gpt-5',
    label: 'gpt-5',
    supportsThinking: true,
    reasoningEfforts: EFFORTS,
  },
  {
    id: 'openai::gpt-5-mini',
    label: 'gpt-5 mini',
    supportsThinking: true,
    reasoningEfforts: EFFORTS,
  },
  { id: 'openai::gpt-4.1', label: 'gpt-4.1', supportsThinking: false },
  {
    id: 'claude-code::claude-opus-4-7',
    label: 'claude opus 4.7',
    supportsThinking: true,
  },
  {
    id: 'openai-codex::gpt-5',
    label: 'gpt-5',
    supportsThinking: true,
    reasoningEfforts: EFFORTS,
  },
  {
    id: 'opencode_go::kimi-k2',
    label: 'kimi k2 (opencode)',
    supportsThinking: false,
  },
  {
    id: 'opencode_go::qwen3-coder',
    label: 'qwen3 coder (opencode)',
    supportsThinking: false,
  },
  {
    id: 'deepseek::deepseek-reasoner',
    label: 'deepseek reasoner',
    supportsThinking: true,
  },
]

const REGISTRY: RegistryWorker[] = [
  {
    name: 'provider-openai',
    description:
      'OpenAI Responses provider worker with Chat Completions compatibility.',
    version: '1.2.10',
    tags: ['llm', 'openai', 'provider'],
    totalDownloads: 1759,
    authorName: 'iii',
    authorVerified: true,
  },
  {
    name: 'provider-anthropic',
    description: 'Anthropic Messages API provider worker.',
    version: '1.3.1',
    tags: ['llm', 'anthropic', 'provider'],
    totalDownloads: 1620,
    authorName: 'iii',
    authorVerified: true,
  },
  {
    name: 'provider-github-copilot',
    description:
      'GitHub Copilot provider worker; signs in with your GitHub account and lists the models your plan allows.',
    version: '0.9.4',
    tags: ['llm', 'provider'],
    totalDownloads: 412,
    authorName: 'iii',
    authorVerified: true,
  },
  {
    name: 'provider-llamacpp',
    description: 'llama.cpp server Chat Completions provider worker.',
    version: '0.4.0',
    tags: ['llm', 'local', 'provider'],
    totalDownloads: 233,
    authorName: 'iii',
    authorVerified: true,
  },
  {
    name: 'cursor',
    description: 'Cursor CLI provider worker using the ACP protocol.',
    version: '0.2.3',
    tags: ['provider'],
    totalDownloads: 97,
    authorName: 'iii',
    authorVerified: true,
  },
]

function PanelFrame({
  width,
  children,
}: {
  width: number
  children: React.ReactNode
}) {
  return (
    <div
      className="flex h-[560px] flex-col overflow-hidden rounded-lg border border-edge bg-panel-raised pt-4 text-ink shadow-floating"
      style={{ width }}
    >
      {children}
    </div>
  )
}

function InteractivePanel({
  width = 520,
  initialModel = 'openai::gpt-5',
  initialEffort = 'medium',
  showReasoningEffort = true,
  automaticLabel,
}: {
  width?: number
  initialModel?: ModelId | null
  initialEffort?: ThinkingLevel
  showReasoningEffort?: boolean
  automaticLabel?: string
}) {
  const [model, setModel] = useState<ModelId | null>(initialModel)
  const [effort, setEffort] = useState<ThinkingLevel>(initialEffort)
  return (
    <PanelFrame width={width}>
      <ModelPickerPanel
        value={model}
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel={effort}
        onChange={setModel}
        onThinkingLevelChange={setEffort}
        onConfigureProvider={() => {}}
        onAddProvider={() => {}}
        showReasoningEffort={showReasoningEffort}
        automatic={
          automaticLabel === undefined
            ? undefined
            : { label: automaticLabel, onSelect: () => setModel(null) }
        }
      />
    </PanelFrame>
  )
}

/** A worker form's model field: the trigger with an Automatic choice. */
function AutomaticField({
  label,
  options = OPTIONS,
  loading = false,
}: {
  label: string
  options?: ModelOption[]
  loading?: boolean
}) {
  const [model, setModel] = useState<ModelId | null>(null)
  return (
    <div className="w-[280px]">
      <ModelPicker
        value={model}
        options={options}
        providers={PROVIDERS}
        thinkingLevel="default"
        onChange={setModel}
        onThinkingLevelChange={() => {}}
        automatic={{ label, onSelect: () => setModel(null) }}
        loading={loading}
        showRefresh={false}
        showProviderConfiguration={false}
        showReasoningEffort={false}
      />
    </div>
  )
}

const meta = {
  title: 'Chat/ModelPicker',
  parameters: { layout: 'centered' },
} satisfies Meta

export default meta
type Story = StoryObj

/** The desktop dropdown body: provider rail, grouped list, effort slider. */
export const Panel: Story = {
  render: () => <InteractivePanel />,
}

/** A model whose provider only advertises a thinking flag — the generic scale. */
export const GenericThinkingLevels: Story = {
  render: () => (
    <InteractivePanel
      initialModel="anthropic::claude-opus-4-7"
      initialEffort="high"
    />
  ),
}

/** A model without reasoning levels keeps the footer, disabled. */
export const FixedEffort: Story = {
  render: () => <InteractivePanel initialModel="openai::gpt-4.1" />,
}

/** Profile pickers hide the effort footer entirely. */
export const WithoutReasoningEffort: Story = {
  render: () => <InteractivePanel showReasoningEffort={false} />,
}

/** The bottom-sheet width: 44px rail targets, taller rows. */
export const Narrow: Story = {
  render: () => <InteractivePanel width={360} />,
}

/** Loading and empty catalogs still offer the add affordance. */
export const Empty: Story = {
  render: () => (
    <PanelFrame width={520}>
      <ModelPickerPanel
        value={null}
        options={[]}
        providers={[]}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        onConfigureProvider={() => {}}
        onAddProvider={() => {}}
      />
    </PanelFrame>
  ),
}

/** Unset and resolved: Automatic leads the list, selected, naming its model. */
export const AutomaticResolved: Story = {
  render: () => (
    <div className="flex flex-col gap-6">
      <AutomaticField label="Automatic · claude opus 4.7" />
      <InteractivePanel
        initialModel={null}
        initialEffort="default"
        showReasoningEffort={false}
        automaticLabel="Automatic · claude opus 4.7"
      />
    </div>
  ),
}

/** Unset with no usable provider: the trigger says so instead of "No models". */
export const AutomaticNothingUsable: Story = {
  render: () => (
    <AutomaticField label="Automatic · no usable model" options={[]} />
  ),
}

/** While the catalog loads, the trigger already reads Automatic. */
export const AutomaticLoading: Story = {
  render: () => <AutomaticField label="Automatic" options={[]} loading />,
}

/** The registry page: installed workers are left out, the rest offer Add. */
export const AddProvider: Story = {
  render: () => (
    <PanelFrame width={520}>
      <div className="px-4 pb-3">
        <h2 className="font-sans text-lg font-semibold text-ink">
          Add a provider
        </h2>
        <p className="font-sans text-sm text-ink-faint">
          Provider workers from the workers registry.
        </p>
      </div>
      <AddProviderPanel
        providers={PROVIDERS}
        registryWorkers={REGISTRY}
        installedWorkerNames={['provider-anthropic', 'provider-openai']}
        onConfigureProvider={() => {}}
      />
    </PanelFrame>
  ),
}

/** The slider alone, across the scale, to check the colour ramp. */
export const EffortSlider: Story = {
  render: () => {
    const options = [{ effort: 'default' }, ...EFFORTS]
    return (
      <div className="flex w-[420px] flex-col gap-6 rounded-lg bg-panel-raised p-4 text-ink shadow-floating">
        {['default', 'low', 'high', 'xhigh'].map((value) => (
          <div key={value} className="rounded-md bg-surface px-4 py-3">
            <ReasoningEffortSlider
              options={options}
              value={value}
              onChange={() => {}}
            />
          </div>
        ))}
      </div>
    )
  },
}

/** The composer's model menu: favorites, All models, effort and footer. A
    search holds the list's height, so the menu never resizes as you type. */
function InteractivePinnedMenu({
  unavailableValue,
}: {
  unavailableValue?: ModelId
} = {}) {
  const [model, setModel] = useState<ModelId | null>(
    unavailableValue ? null : (OPTIONS[0]?.id ?? null),
  )
  const [effort, setEffort] = useState<ThinkingLevel>('medium')
  const [stored, setStored] = useState<PinnedModel[]>(
    // The same GPT-5 under an API key and under the Codex subscription.
    [
      'anthropic::claude-opus-4-7',
      'openai::gpt-5',
      'openai-codex::gpt-5',
      'claude-code::claude-opus-4-7',
      'openai::gpt-5-mini',
    ].map((id) => ({ id, effort: 'default' })),
  )
  return (
    <div className="flex max-h-[560px] w-[400px] flex-col overflow-hidden rounded-xl border border-edge bg-popover text-ink shadow-floating">
      <PinnedModelMenu
        value={model}
        options={OPTIONS}
        providers={PROVIDERS}
        pinned={pinnedModelsFor(stored, DEFAULT_HARNESS_ID, OPTIONS)}
        listed={listedIn(stored, DEFAULT_HARNESS_ID)}
        thinkingLevel={effort}
        efforts={[]}
        onSelect={(id) => setModel(id)}
        onThinkingLevelChange={setEffort}
        onPinnedChange={(next) =>
          setStored((list) => arrangeModels(list, DEFAULT_HARNESS_ID, next))
        }
        onToggleFavorite={(id) =>
          setStored((list) =>
            toggleStar(list, id, DEFAULT_HARNESS_ID, 'default'),
          )
        }
        onAddProvider={() => {}}
        onEdit={() => {}}
        unavailableValue={unavailableValue}
      />
    </div>
  )
}

export const PinnedMenu: Story = {
  render: () => <InteractivePinnedMenu />,
}

/** Two Claude Code accounts: rows name the one this chat runs on. Codex and
    the API keys name theirs in the row's tooltip. */
const ACCOUNTS: ProviderAccounts = new Map([
  [
    'claude-code',
    {
      label: 'Work',
      title: 'Claude Code account Work (work@example.com)',
      color: 'blue',
      multiple: true,
      email: 'work@example.com',
      method: 'Claude Max account',
    },
  ],
  [
    'openai-codex',
    {
      label: 'me@example.com',
      title: 'ChatGPT account me@example.com',
      multiple: false,
      detail: '0f2b4c6d-1111',
      email: 'me@example.com',
      method: 'ChatGPT Pro account',
    },
  ],
  [
    'openai',
    {
      label: 'sk-…a1b2',
      title: 'API key sk-…a1b2',
      multiple: false,
      method: 'API key',
    },
  ],
])

export const PinnedMenuAccounts: Story = {
  render: () => (
    <ProviderAccountsProvider value={ACCOUNTS}>
      <InteractivePinnedMenu />
    </ProviderAccountsProvider>
  ),
}

/** The chat's provider is restarting: its model stays, marked unavailable. */
export const PinnedMenuUnavailable: Story = {
  render: () => (
    <ProviderAccountsProvider value={ACCOUNTS}>
      <InteractivePinnedMenu unavailableValue="openai-codex::gpt-5" />
    </ProviderAccountsProvider>
  ),
}

/** The composer trigger, for each way of paying and while a provider is away. */
export const TriggerIdentity: Story = {
  render: () => (
    <ProviderAccountsProvider value={ACCOUNTS}>
      <div className="flex w-[360px] flex-col gap-2">
        {[
          'openai::gpt-5',
          'openai-codex::gpt-5',
          'claude-code::claude-opus-4-7',
          'openai-codex::gpt-5.5-missing',
        ].map((id) => (
          <ModelPicker
            key={id}
            value={id}
            options={OPTIONS}
            providers={PROVIDERS}
            thinkingLevel="default"
            onChange={() => {}}
            onThinkingLevelChange={() => {}}
            showRefresh={false}
            triggerAppearance="subtle"
          />
        ))}
      </div>
    </ProviderAccountsProvider>
  ),
}
