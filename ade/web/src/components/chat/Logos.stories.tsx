import type { Meta, StoryObj } from '@storybook/react-vite'
import type { ReactNode } from 'react'
import { ConversationGroupHeader } from '@/components/sidebar/ConversationGroupHeader'
import { BrandLogo } from '@/components/ui/BrandLogo'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  BUILT_IN_HARNESS,
  type HarnessCatalog,
  type HarnessEntry,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { EVERY_LOGO } from '@/lib/logos'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { JUDGE_OPTIONS } from '@/lib/onboarding/catalog'
import { HarnessesSection } from '@/pages/Configuration/tabs/HarnessesSection'
import type { ModelOption } from '@/types/chat'
import { HarnessMark } from './HarnessMark'
import { HarnessPicker } from './HarnessPicker'
import { Message } from './Message'
import { ModelPicker, ModelPickerPanel } from './ModelPicker'
import { ProviderIcon } from './ProviderIcon'

/*
 * Every logo in every spot. A row is one harness or one model service, a
 * column one place the console shows it: a row whose cells differ is a place
 * with a logo of its own. `lib/logos/logo-conformance.test.tsx` reads this
 * page and fails on such a row.
 */

const own =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 0l8 8-8 8-8-8z"/></svg>'

const harness = (
  id: string,
  name: string,
  more: Partial<HarnessEntry> = {},
): HarnessEntry => ({
  ...BUILT_IN_HARNESS,
  id,
  name,
  description: 'Made up for this page',
  worker: id.startsWith('acp-') ? 'acp-client' : id,
  ...more,
})

/** iii, the workers that run their harness themselves, acp-client's agents
 *  (`acp-client/src/builtin.rs`), and two agents nobody here knows. */
export const HARNESSES: readonly HarnessEntry[] = [
  BUILT_IN_HARNESS,
  harness('claude-code', 'Claude Code'),
  harness('claude-tmux', 'Claude Code (tmux)', { mark: 'claude-code' }),
  harness('acp-codex', 'Codex'),
  harness('acp-antigravity', 'Antigravity'),
  harness('acp-omp', 'omp'),
  harness('acp-opencode', 'OpenCode'),
  harness('acp-amp', 'Amp'),
  harness('acp-auggie', 'Auggie CLI'),
  harness('acp-autohand', 'Autohand Code'),
  harness('acp-bob', 'Bob'),
  harness('acp-cline', 'Cline'),
  harness('acp-codebuddy', 'Codebuddy Code'),
  harness('acp-copilot', 'GitHub Copilot'),
  harness('acp-cortex', 'Cortex Code'),
  harness('acp-corust', 'Corust Agent'),
  harness('acp-crow', 'crow-cli'),
  harness('acp-cursor', 'Cursor'),
  harness('acp-deepagents', 'DeepAgents'),
  harness('acp-devin', 'Devin'),
  harness('acp-dimcode', 'DimCode'),
  harness('acp-dirac', 'Dirac'),
  harness('acp-droid', 'Factory Droid'),
  harness('acp-duo', 'GitLab Duo'),
  harness('acp-fast-agent', 'fast-agent'),
  harness('acp-gemini', 'Gemini CLI'),
  harness('acp-glm-acp', 'GLM ACP Agent'),
  harness('acp-goose', 'goose'),
  harness('acp-grok', 'Grok Build'),
  harness('acp-harn', 'Harn'),
  harness('acp-junie', 'Junie'),
  harness('acp-kilo', 'Kilo'),
  harness('acp-kimchi', 'Kimchi'),
  harness('acp-kimi', 'Kimi Code'),
  harness('acp-kiro', 'Kiro CLI'),
  harness('acp-minimax', 'MiniMax Code'),
  harness('acp-minion-code', 'Minion Code'),
  harness('acp-muse', 'Muse Code'),
  harness('acp-nova', 'Nova'),
  harness('acp-pi', 'pi'),
  harness('acp-poolside', 'Poolside'),
  harness('acp-qoder', 'Qoder CLI'),
  harness('acp-qwen', 'Qwen Code'),
  harness('acp-sigit', 'siGit Code'),
  harness('acp-stakpak', 'Stakpak'),
  harness('acp-vibe', 'Mistral Vibe'),
  harness('acp-vtcode', 'VT Code'),
  harness('acp-own-logo', 'Unknown, brings its logo', { icon_svg: own }),
  harness('acp-no-logo', 'Unknown, no logo'),
]

const provider = (
  id: string,
  display_name: string,
  icon_svg?: string,
): ProviderListEntry => ({
  id,
  display_name,
  supports_model_listing: true,
  configured: true,
  available: true,
  ...(icon_svg ? { icon_svg } : {}),
})

/** The provider workers of this repository, and two nobody here knows. */
export const PROVIDERS: readonly ProviderListEntry[] = [
  provider('anthropic', 'Anthropic'),
  provider('claude-code', 'Claude Code'),
  provider('openai', 'OpenAI'),
  provider('openai-codex', 'Codex'),
  provider('antigravity', 'Antigravity'),
  provider('command-code', 'Command Code'),
  provider('cursor', 'Cursor'),
  provider('deepseek', 'DeepSeek'),
  provider('elevenlabs', 'ElevenLabs'),
  provider('gemini', 'Gemini'),
  provider('github-copilot', 'GitHub Copilot'),
  provider('kimi', 'Kimi'),
  provider('llamacpp', 'llama.cpp'),
  provider('opencode-go', 'OpenCode'),
  provider('openrouter', 'OpenRouter'),
  provider('sarvam', 'Sarvam'),
  provider('xai', 'xAI'),
  provider('zai', 'Z.ai'),
  provider('own-logo', 'Unknown, brings its logo', own),
  provider('no-logo', 'No logo, unknown'),
]

const catalog: HarnessCatalog = { default: 'iii', harnesses: [...HARNESSES] }
const optionOf = (id: string): ModelOption => ({
  id: `${id}::made-up-1`,
  label: 'Made Up 1',
})
const noop = () => undefined

function Spots({
  title,
  columns,
  children,
}: {
  title: string
  columns: readonly string[]
  children: ReactNode
}) {
  return (
    <section data-logo-spots={title} className="flex flex-col gap-2">
      <h2 className="text-base font-semibold text-ink">{title}</h2>
      <div className="grid auto-cols-fr grid-flow-col text-xs font-medium text-ink-faint">
        {columns.map((column) => (
          <span key={column} className="p-1">
            {column}
          </span>
        ))}
      </div>
      {children}
    </section>
  )
}

/** The made-up harnesses for `LogoSheet`; the answer puts the stores back. */
export function pinHarnesses(): () => void {
  setChatCapabilitiesForTests({ harnesses: true })
  setHarnessCatalogForTests(catalog)
  return () => {
    setChatCapabilitiesForTests(null)
    setHarnessCatalogForTests(null)
  }
}

/** Every logo in every spot, in the theme of the page. */
export function LogoSheet() {
  return (
    <div className="flex h-dvh w-full flex-col gap-10 overflow-y-auto bg-bg p-6 text-ink *:shrink-0">
      <Spots
        title="Harnesses"
        columns={['Composer', 'Chat header', 'Sidebar section']}
      >
        {HARNESSES.map((entry) => (
          <div
            key={entry.id}
            data-logo-row={`harness:${entry.id}`}
            className="grid auto-cols-fr grid-flow-col items-center"
          >
            <div className="min-w-0 p-1">
              <HarnessPicker
                catalog={catalog}
                value={entry.id}
                locked={false}
                onChange={noop}
              />
            </div>
            <div className="min-w-0 p-1">
              <span className="flex items-center gap-2 text-ink-faint">
                <HarnessMark harness={entry} />
                <span className="truncate text-sm text-ink">A chat</span>
              </span>
            </div>
            <div className="min-w-0 p-1">
              <ConversationGroupHeader
                label={entry.name}
                count={2}
                collapsed={false}
                onToggle={noop}
                harness={entry}
              />
            </div>
          </div>
        ))}
      </Spots>
      <Spots
        title="Model services"
        columns={['Picker', 'Reply', 'Beside its name', 'Large']}
      >
        {PROVIDERS.map((entry) => (
          <div
            key={entry.id}
            data-logo-row={`provider:${entry.id}`}
            className="grid auto-cols-fr grid-flow-col items-center"
          >
            <div className="min-w-0 p-1">
              <ModelPicker
                value={optionOf(entry.id).id}
                options={[optionOf(entry.id)]}
                providers={[entry]}
                thinkingLevel="medium"
                onChange={noop}
                onThinkingLevelChange={noop}
              />
            </div>
            <div className="min-w-0 p-1">
              {entry.icon_svg ? (
                <span className="text-xs text-ink-faint">
                  Known once the router lists it
                </span>
              ) : (
                <Message
                  message={{
                    id: `reply-${entry.id}`,
                    role: 'assistant',
                    content: 'Done.',
                    model: 'made-up-1',
                    provider: entry.id,
                    createdAt: 0,
                  }}
                />
              )}
            </div>
            <div className="min-w-0 p-1">
              <span className="flex items-center gap-2 text-xs text-ink-faint">
                <ProviderIcon
                  providerId={entry.id}
                  iconSvg={entry.icon_svg}
                  label={entry.display_name}
                />
                {entry.display_name}
              </span>
            </div>
            <div className="min-w-0 p-1">
              <ProviderIcon
                providerId={entry.id}
                iconSvg={entry.icon_svg}
                label={entry.display_name}
                className="size-7"
              />
            </div>
          </div>
        ))}
      </Spots>
      <Spots title="Judges" columns={['Setup']}>
        {JUDGE_OPTIONS.map(({ id, title }) => (
          <div
            key={id}
            data-logo-row={`judge:${id}`}
            className="flex items-center gap-2 p-1 text-sm"
          >
            <ProviderIcon providerId={`judge-${id}`} label={title} />
            {title}
          </div>
        ))}
      </Spots>
      <Spots title="The whole set" columns={[]}>
        <div data-logo-list="set" className="flex flex-wrap gap-4">
          {EVERY_LOGO.map((found) => (
            <span
              key={found.name}
              className="flex w-40 items-center gap-2 text-xs text-ink-faint"
            >
              <BrandLogo found={found} label={found.name} />
              {found.name}
            </span>
          ))}
        </div>
      </Spots>
      <section data-logo-list="picker">
        <ModelPickerPanel
          value={null}
          options={PROVIDERS.map((entry) => optionOf(entry.id))}
          providers={[...PROVIDERS]}
          thinkingLevel="medium"
          onChange={noop}
          onThinkingLevelChange={noop}
          showReasoningEffort={false}
          autoFocusFilter={false}
        />
      </section>
      <section data-logo-list="settings">
        <HarnessesSection />
      </section>
    </div>
  )
}

const meta: Meta<typeof LogoSheet> = {
  title: 'Chat/Logos',
  component: LogoSheet,
  parameters: { layout: 'fullscreen' },
  beforeEach: pinHarnesses,
  // The rest are read by lib/logos/logo-conformance.test.tsx.
  includeStories: ['Light', 'Dark'],
}
export default meta

type Story = StoryObj<typeof LogoSheet>

export const Light: Story = { globals: { theme: 'light' } }
export const Dark: Story = { globals: { theme: 'dark' } }
