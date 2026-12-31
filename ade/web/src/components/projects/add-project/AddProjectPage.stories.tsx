import type { Meta, StoryObj } from '@storybook/react-vite'
import { type ComponentProps, useRef } from 'react'
import { fn } from 'storybook/test'
import { CommandPalette } from '@/components/CommandPalette'
import { NO_CHAT_CAPABILITIES } from '@/lib/chat-capabilities'
import { AddProjectPage, type AddProjectPageHandle } from './AddProjectPage'

const readInventory = async () => ({ workers: [], functions: [], error: null })

/** Where the page stands: in the command palette. */
function InPalette(props: ComponentProps<typeof AddProjectPage>) {
  const page = useRef<AddProjectPageHandle>(null)
  return (
    <CommandPalette
      open
      onClose={props.onClose}
      localEntries={[]}
      onOpenWorker={() => {}}
      onOpenFunction={() => {}}
      readInventory={readInventory}
      page={{
        label: 'Add project',
        onEscape: () => page.current?.back(),
        content: <AddProjectPage {...props} ref={page} />,
      }}
    />
  )
}

const EVERYTHING = {
  ...NO_CHAT_CAPABILITIES,
  loaded: true,
  projects: true,
  cloneProjects: true,
  createNewProjects: true,
  cloneRepositories: true,
  createRepositories: true,
  repositorySources: [
    { worker: 'github', canList: false, canSearch: false },
    { worker: 'gitlab', canList: false, canSearch: false },
  ],
}

/* The gallery has no engine, so no folder and no repository is listed. */
const meta = {
  title: 'Projects/AddProjectPage',
  component: AddProjectPage,
  parameters: { layout: 'fullscreen' },
  render: (args) => <InPalette {...args} />,
  args: {
    projects: [],
    capabilities: EVERYTHING,
    canBrowse: false,
    projectsFolder: '~/projects',
    currentProjectCwd: null,
    onExit: fn(),
    onClose: fn(),
    openProject: fn(),
    openExistingProject: fn(),
    openFolder: fn(async () => {}),
    openWorkerSetup: fn(),
    captureProjectOpen: () => () => true,
  },
} satisfies Meta<typeof AddProjectPage>

export default meta
type Story = StoryObj<typeof meta>

/** All a project can come from. Every page can be reached from here. */
export const Sources: Story = {}

/** The IDE worker is older than the harness: what it can't do says so. */
export const SetupRequired: Story = {
  args: {
    capabilities: {
      ...EVERYTHING,
      cloneRepositories: false,
      createRepositories: false,
    },
  },
}

/** No worker for a service: they clone by address all the same. */
export const NoServiceWorkers: Story = {
  args: { capabilities: { ...EVERYTHING, repositorySources: [] } },
}

/** Opened at one source, as the palette's search does. */
export const AtGitHub: Story = {
  args: { ...NoServiceWorkers.args, source: 'github' },
}

/** An older harness: only a folder that is there; the others say why. */
export const OlderHarness: Story = {
  args: {
    capabilities: {
      ...EVERYTHING,
      cloneProjects: false,
      createNewProjects: false,
    },
  },
}
