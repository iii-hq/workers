import type { Meta, StoryObj } from '@storybook/react-vite'
import { seedTerminalSessionsForTests } from '@/lib/terminal-sessions'
import {
  SettingsList,
  SettingsPageBody,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { TerminalSessionsRow } from './TerminalSessionsRow'

/* Settings › Chat › "New Claude Code sessions", under the accounts row. */
function ChatSection() {
  return (
    <SettingsPageBody>
      <SettingsSection title="Chat">
        <SettingsList>
          <SettingsRow
            label="Claude Code accounts"
            description="Sign in, and pick an account per project."
          />
          <TerminalSessionsRow />
        </SettingsList>
      </SettingsSection>
    </SettingsPageBody>
  )
}

const meta = {
  title: 'Settings/TerminalSessionsRow',
  component: ChatSection,
  parameters: { layout: 'padded' },
} satisfies Meta<typeof ChatSection>

export default meta
type Story = StoryObj<typeof meta>

const withAsk = (ask: boolean) => () => {
  seedTerminalSessionsForTests({ ask })
  return () => seedTerminalSessionsForTests(null)
}

/** On, the default. */
export const On: Story = { beforeEach: withAsk(true) }

/** After "Stop asking about new sessions". */
export const Off: Story = { beforeEach: withAsk(false) }
