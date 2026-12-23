import type { Meta, StoryObj } from '@storybook/react-vite'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import {
  type ClaudeAccountsGate,
  seedClaudeAccountsForTests,
} from '@/lib/backend/claude-accounts'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import {
  splitsFixture,
  usageFixture,
} from '@/stories/fixtures/claude-accounts-fixtures'
import { ClaudeCodeAccountsSection } from './ClaudeAccountsDialog'
import { ClaudeCodeSkipPermissionsSection } from './SkipPermissionsSwitch'

const NOW = Date.now()

/**
 * The Claude Code provider's own screen (the model picker's Claude Code
 * page) as `ProviderConfigurationPanel` lays it out: the accounts, then
 * "Skip permission prompts" (claude-code-skip-permissions §5). The switch
 * follows D8 alone, so it shows without tmux too, where the accounts don't.
 * The Acme demo's accounts; turning the switch on opens the confirmation,
 * nothing is saved.
 */
function ClaudeCodeProviderScreen() {
  return (
    <div className="w-[30rem] max-w-full px-5 pb-5 font-inter">
      <ClaudeCodeAccountsSection />
      <ClaudeCodeSkipPermissionsSection />
    </div>
  )
}

function seed(gate: ClaudeAccountsGate, skip: boolean) {
  setChatCapabilitiesForTests({
    chatSettings: true,
    harnesses: true,
    harnessRetry: true,
    tmuxAccounts: gate !== 'none',
    tmuxCredential: gate === 'full',
    projects: false,
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        id: 'claude-code',
        name: 'Claude Code',
        description: 'Anthropic’s agent, on your Claude subscription',
        worker: 'provider-claude-code',
        state: 'ready',
        mark: 'claude-code',
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
    ],
  })
  seedChatSettingsForTests({
    descriptions: { agent_writes: true },
    claude_code: { skip_permissions: skip },
  })
  seedClaudeAccountsForTests({
    usage: usageFixture(NOW),
    splits: splitsFixture(NOW),
    gate,
  })
  return () => {
    setChatCapabilitiesForTests(null)
    setHarnessCatalogForTests(null)
    seedChatSettingsForTests(null)
    seedClaudeAccountsForTests(null)
  }
}

const meta = {
  title: 'Chat/ClaudeCodeProviderScreen',
  component: ClaudeCodeProviderScreen,
  parameters: { layout: 'padded' },
} satisfies Meta<typeof ClaudeCodeProviderScreen>

export default meta
type Story = StoryObj<typeof meta>

/** The accounts, then the switch (off, the default). */
export const WithAccounts: Story = { beforeEach: () => seed('full', false) }

/** No tmux: no accounts, the switch still shows (on here). */
export const WithoutTmux: Story = { beforeEach: () => seed('none', true) }
