import type { Meta, StoryObj } from '@storybook/react-vite'
import { ALL_HARNESS_CAPABILITIES, type HarnessEntry } from '@/lib/harnesses'
import { HarnessSwitchLine } from './HarnessSwitchLine'
import { ReplyHarnessContext } from './reply-harness'

const row = (id: string, name: string): HarnessEntry => ({
  id,
  name,
  description: '',
  worker: 'acp-client',
  state: 'ready',
  capabilities: ALL_HARNESS_CAPABILITIES,
})
const harnesses = [
  row('iii', 'iii'),
  row('acp-codex', 'Codex'),
  row('claude-code', 'Claude Code'),
]

const meta: Meta<typeof HarnessSwitchLine> = {
  title: 'Chat/HarnessSwitchLine',
  component: HarnessSwitchLine,
  decorators: [
    (Story) => (
      <ReplyHarnessContext.Provider
        value={{
          id: 'claude-code',
          name: 'Claude Code',
          modelOptions: [],
          catalog: { default: 'iii', harnesses },
        }}
      >
        <Story />
      </ReplyHarnessContext.Provider>
    ),
  ],
}
export default meta
type Story = StoryObj<typeof HarnessSwitchLine>

export const WithModels: Story = {
  args: {
    from: 'acp-codex',
    to: 'claude-code',
    replies: {
      before: { model: 'gpt-6.3-astra' },
      after: { model: 'claude-opus-5-6' },
    },
  },
}

export const NotAnsweredYet: Story = {
  args: { from: 'iii', to: 'claude-code' },
}
