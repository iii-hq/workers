import type { Meta, StoryObj } from '@storybook/react-vite'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import {
  SettingsList,
  SettingsPageBody,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { SkipPermissionsRow } from './SkipPermissionsRow'

/**
 * Settings › Chat › "Skip permission prompts" (claude-code-skip-permissions
 * §5) under the Claude Code accounts row, on an engine where D8 holds: the
 * harness reports `claude_code` and the catalogue lists `claude-code`.
 * Turning it on opens the confirmation; nothing is saved here.
 */
function ChatSection() {
  return (
    <SettingsPageBody>
      <SettingsSection title="Chat">
        <SettingsList>
          <SettingsRow
            label="Claude Code accounts"
            description="Sign in, and pick an account per project."
          />
          <SkipPermissionsRow />
        </SettingsList>
      </SettingsSection>
    </SettingsPageBody>
  )
}

function engineWith(skip: boolean) {
  setChatCapabilitiesForTests({ chatSettings: true, harnesses: true })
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
  return () => {
    setChatCapabilitiesForTests(null)
    setHarnessCatalogForTests(null)
    seedChatSettingsForTests(null)
  }
}

const meta = {
  title: 'Settings/SkipPermissionsRow',
  component: ChatSection,
  parameters: { layout: 'padded' },
} satisfies Meta<typeof ChatSection>

export default meta
type Story = StoryObj<typeof meta>

/** Off, the default (D1). */
export const Off: Story = { beforeEach: () => engineWith(false) }

/** On: Claude Code runs with --dangerously-skip-permissions. */
export const On: Story = { beforeEach: () => engineWith(true) }
