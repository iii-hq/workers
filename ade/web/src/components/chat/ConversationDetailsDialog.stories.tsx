import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import type { ChatProject } from '@/lib/backend/projects'
import type { ConversationDetailsDialog } from './ConversationDetailsDialog'

const NOW = Date.now()

const PROJECTS: ChatProject[] = [
  {
    id: 'prj_acme_web',
    name: 'acme-web',
    color: 'blue',
    folders: ['/home/me/work/acme/web'],
    created_at_ms: NOW,
    updated_at_ms: NOW,
  },
]

/* The Session-Details board without the auto-compact and account rows
   (phases 3 and 4): the Acme demo, never real sessions. */
const meta = {
  title: 'Chat/ConversationDetailsDialog',
  parameters: { layout: 'centered' },
  args: {
    open: true,
    onOpenChange: fn(),
    onSave: async () => {},
    projects: PROJECTS,
    conversation: {
      title: 'Webhook retries',
      projectId: 'prj_acme_web',
      sessionMetadata: {},
    },
  },
} satisfies Meta<typeof ConversationDetailsDialog>

export default meta
type Story = StoryObj<typeof meta>

/** On an engine with projects. */
export const Default: Story = {}

/** An engine without projects: the name only. */
export const OlderEngine: Story = {
  args: {
    projects: undefined,
    conversation: {
      title: 'Regex for log lines',
      sessionMetadata: {},
    },
  },
}
