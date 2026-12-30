import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createBranchPicker } from '../BranchPicker'
import type { Head } from '../worktree-head'

const probe = vi.hoisted(() => ({ head: undefined as unknown }))

// The real components are supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui', () => {
  const Pass = ({ children }: { children?: ReactNode }) => <>{children}</>
  const None = () => null
  return {
    Button: Pass,
    Dialog: None,
    DialogContent: Pass,
    DialogDescription: Pass,
    DialogTitle: Pass,
    Input: None,
    LiveRegion: None,
    Popover: Pass,
    PopoverContent: None,
    PopoverTrigger: Pass,
    Tooltip: Pass,
    TooltipContent: None,
    TooltipTrigger: ({ render }: { render: ReactNode }) => <>{render}</>,
    uiClasses: {},
  }
})
vi.mock('@iii-workers/icons', async (original) => ({
  ...(await original<typeof import('@iii-workers/icons')>()),
  GitBranch: () => <i>branch-icon</i>,
}))
vi.mock('../RepoSetup', () => ({ RepoSetup: () => null }))
vi.mock('../WorktreeForms', () => ({
  CheckoutQuestionDialog: () => null,
  DeleteBranchDialog: () => null,
  MergeForm: () => null,
  RemoveWorktreeDialog: () => null,
  mergeable: () => false,
  WARNING: /never/,
}))
vi.mock('../use-worktree-ops', () => ({ useWorktreeOps: () => ({ list: null, busy: false, note: null, noteSeq: 0 }) }))
vi.mock('../worktree-head', () => ({ useHeadProbe: () => probe.head }))

const Picker = createBranchPicker({} as never)
const chip = (head: Head | null | undefined | 'unread', workingDir: string | null = '/home/iii/Projects/demo') => {
  probe.head = head
  return renderToStaticMarkup(
    <Picker sessionId="s" isStreaming={false} metadata={{}} setMetadata={() => {}} workingDir={workingDir} />,
  )
}

describe('the composer’s branch chip', () => {
  beforeEach(() => {
    probe.head = undefined
  })

  it('names the branch in a repository', () => {
    const html = chip({ branch: 'main', worktree: '/r', linked: false, dirty: false })
    expect(html).toContain('branch-icon')
    expect(html).toContain('main')
  })

  it('offers a repository, and no branch, in a folder without one', () => {
    const html = chip(null)
    expect(html).toContain('Create repository')
    expect(html).not.toContain('branch-icon')
  })

  it('shows no branch before the folder is read', () => {
    const html = chip(undefined)
    expect(html).toContain('data-loading')
    expect(html).not.toContain('branch-icon')
  })

  it('shows nothing for a folder that could not be read, or for none', () => {
    expect(chip('unread')).toBe('')
    expect(chip(null, null)).toBe('')
  })
})
