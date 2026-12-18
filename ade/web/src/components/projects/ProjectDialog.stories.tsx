import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { ProjectDialog } from './ProjectDialog'

const NOW = Date.now()

const ACME: ChatProject = {
  id: 'prj_acme_web',
  name: 'acme-web',
  color: 'blue',
  folders: [
    '/home/me/work/acme/web',
    '/home/me/work/acme/api',
    '/home/me/work/acme/infra',
  ],
  created_at_ms: NOW,
  updated_at_ms: NOW,
}
const BILLING: ChatProject = {
  ...ACME,
  id: 'prj_billing',
  name: 'billing-api',
  color: 'purple',
  folders: ['/home/me/work/billing'],
}

const CONVERSATIONS = [
  { id: 'a', workingDir: '/home/me/work/acme/web' },
  { id: 'b', workingDir: '/home/me/work/acme/web' },
  { id: 'c', workingDir: '/home/me/work/acme/web/src' },
  { id: 'd', workingDir: '/home/me/work/acme/api' },
]

/* The Project-Settings board, without its account and auto-compact
   sections (phases 4 and 3). Saving is a no-op here. */
const meta = {
  title: 'Chat/ProjectDialog',
  component: ProjectDialog,
  parameters: { layout: 'centered' },
  args: {
    open: true,
    onOpenChange: fn(),
    projects: [BILLING],
    conversations: CONVERSATIONS,
    save: async (input: { name: string }) => ({
      project: { ...ACME, name: input.name },
      moved: 4,
    }),
  },
} satisfies Meta<typeof ProjectDialog>

export default meta
type Story = StoryObj<typeof meta>

/** "New project" with three folders and "Bring the 4 conversations…". */
export const NewProject: Story = {
  args: {
    initialFolders: ACME.folders,
  },
}

/** "Edit project": its values, "Save". */
export const EditProject: Story = {
  args: {
    project: ACME,
    projects: [ACME, BILLING],
  },
}

/** "New project" with the auto-compact section, as on an engine that has it. */
export const NewProjectWithAutocompact: Story = {
  args: { initialFolders: ACME.folders },
  beforeEach: () => {
    setChatCapabilitiesForTests({ autocompact: true })
    return () => setChatCapabilitiesForTests(null)
  },
}

/**
 * An engine with Claude Code's skip setting (claude-code-skip-permissions
 * §5, D8): the harness reports `claude_code` and the catalogue lists the
 * `claude-code` harness. `skip` is the global switch.
 */
function withPermissionPrompts(skip: boolean) {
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

const DEMO_WEB: ChatProject = {
  ...ACME,
  folders: ['/home/dev/acme-web'],
}

/** "Edit project" on a project that always skips prompts ("Skip"). */
export const EditProjectSkippingPrompts: Story = {
  args: {
    project: { ...DEMO_WEB, skip_permissions: { mode: 'on' } },
    projects: [DEMO_WEB, BILLING],
    conversations: [{ id: 'a', workingDir: '/home/dev/acme-web' }],
  },
  beforeEach: () => withPermissionPrompts(false),
}

/** "New project" while the global switch skips: Default names Skip. */
export const NewProjectDefaultSkip: Story = {
  args: {
    initialFolders: ['/home/dev/acme-web'],
    conversations: [{ id: 'a', workingDir: '/home/dev/acme-web' }],
  },
  beforeEach: () => withPermissionPrompts(true),
}
