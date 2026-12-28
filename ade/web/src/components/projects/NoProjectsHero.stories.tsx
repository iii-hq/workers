import type { Meta, StoryObj } from '@storybook/react-vite'
import { NoProjectsHero } from './NoProjectsHero'

/** On a new chat's page, for somebody who has no project yet. */
const meta = {
  title: 'Projects/NoProjectsHero',
  component: NoProjectsHero,
  args: { chatId: 'chat' },
  render: (args) => (
    <div className="flex flex-col items-center gap-5 p-8 text-center">
      <NoProjectsHero {...args} />
    </div>
  ),
} satisfies Meta<typeof NoProjectsHero>

export default meta
export const NoProjects: StoryObj<typeof meta> = {}
