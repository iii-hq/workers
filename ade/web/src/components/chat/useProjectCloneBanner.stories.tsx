import type { Meta, StoryObj } from '@storybook/react-vite'
import type { ProjectClone } from '@/lib/backend/project-clone-status'
import { useProjectCloneBanner } from './useProjectCloneBanner'

function CloneBanner(clone: Partial<ProjectClone>) {
  const { projectCloneBanner } = useProjectCloneBanner({
    id: 'web',
    name: 'web',
    color: 'teal',
    folders: ['/home/ada/projects/web'],
    created_at_ms: 0,
    updated_at_ms: 0,
    clone: {
      id: 'clone',
      url: 'https://example.com/acme/web.git',
      path: '/home/ada/projects/web',
      state: 'running',
      revision: 1,
      stage: 'receiving',
      heard_at: 0,
      started_at: 0,
      ...clone,
    },
  })
  return <div className="w-full max-w-190 p-4">{projectCloneBanner}</div>
}

/** Above the composer, while the chat's project has no folder yet. */
const meta = {
  title: 'Chat/ProjectCloneBanner',
  component: CloneBanner,
} satisfies Meta<typeof CloneBanner>

export default meta
type Story = StoryObj<typeof meta>

export const Cloning: Story = {
  args: {
    percent: 42,
    received_bytes: 88_000_000,
    bytes_per_second: 6_400_000,
  },
}

export const Failed: Story = {
  args: {
    state: 'failed',
    failure: {
      reason: 'not_found',
      message:
        'This repository was not found, or this computer’s sign-in can’t see it.',
    },
  },
}

export const Cancelled: Story = { args: { state: 'stopped' } }
