import type { Meta, StoryObj } from '@storybook/react-vite'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import { SettingsList } from '../components/primitives'
import { ManageChatsRow } from './ManageChatsRow'

const meta = {
  title: 'Configuration/ManageChatsRow',
  component: ManageChatsRow,
  parameters: { layout: 'padded' },
  render: () => (
    <SettingsList>
      <ManageChatsRow />
    </SettingsList>
  ),
} satisfies Meta<typeof ManageChatsRow>

export default meta
type Story = StoryObj<typeof meta>

const stored = (on: boolean) => () => {
  seedChatSettingsForTests({
    descriptions: { agent_writes: true },
    agents_manage_chats: on,
  })
}

export const Off: Story = { beforeEach: stored(false) }
export const On: Story = { beforeEach: stored(true) }
