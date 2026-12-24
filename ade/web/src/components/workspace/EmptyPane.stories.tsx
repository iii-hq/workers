import {
  Activity,
  Box,
  Clock,
  Code,
  Database,
  Eye,
  Globe,
  Library,
  MessageSquare,
  Monitor,
  SquareFunction,
  SquareKanban,
} from '@iii-workers/icons'
import type { Meta, StoryObj } from '@storybook/react-vite'
import type { TabScreen } from '@/lib/workspace-tabs'
import { EmptyPane } from './EmptyPane'
import type { ScreenOption } from './use-screen-options'

const page = (
  value: string,
  label: string,
  icon: ScreenOption['icon'],
  description: string,
  source?: string,
): ScreenOption => ({
  value: value as TabScreen,
  label,
  icon,
  description,
  source,
})

/** The pages a stack with the usual workers offers. */
const OPTIONS: ScreenOption[] = [
  page('chat', 'chat', MessageSquare, 'Conversations and functions.'),
  page('traces', 'traces', Activity, 'Execution traces and spans.'),
  page('workers', 'workers', Box, 'Connected runtime workers.'),
  page('ext:browser', 'browser', Globe, 'Browser sessions and automation.', 'browser'),
  page('ext:computer', 'computer', Monitor, 'Desktop sessions and controls.', 'computer'),
  page('ext:functions', 'functions', SquareFunction, 'Registered runtime functions.', 'console'),
  page('ext:observers', 'observers', Eye, 'Observers and the functions they observe.', 'console'),
  page('ext:cron', 'Schedules', Clock, 'Work that starts at a time.', 'cron'),
  page('ext:database', 'database', Database, 'Database connections and queries.', 'database'),
  page('ext:ide', 'IDE', Code, 'Files, editor, git and terminal.', 'ide'),
  page('ext:directory', 'Agents & Skills', Library, 'Agents, skills and kits.', 'iii-directory'),
  page('ext:kanban', 'Kanban', SquareKanban, 'Tickets by status, assigned to agents.', 'kanban'),
]

const meta = {
  title: 'Workspace/EmptyPane',
  component: EmptyPane,
  parameters: { layout: 'fullscreen' },
  args: { screenOptions: OPTIONS, onAttach: () => {}, onRemove: () => {} },
  decorators: [
    (Story) => (
      <div className="flex h-[52rem] bg-background">
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof EmptyPane>

export default meta
type Story = StoryObj<typeof meta>

/** A new tab: every page, console first, then the workers'. */
export const NewTab: Story = {}
