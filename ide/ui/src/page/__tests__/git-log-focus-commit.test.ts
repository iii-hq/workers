import type { ReactElement } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { GitLogTab } from '../GitLogTab'
import type { LogFilter, RefsSnapshot } from '../git-log-window'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
  memo: <T>(component: T) => component,
}))

// The filter each render handed the log.
const picked = vi.hoisted(() => [] as Array<string | null>)
const listed = vi.hoisted(() => ({ shas: [] as string[] }))

// The real components are supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui', () => {
  const Pass = () => null
  return {
    ConfirmDialog: Pass,
    EmptyState: Pass,
    LiveRegion: Pass,
    Tabs: Pass,
    TabsContent: Pass,
    TabsList: Pass,
    TabsTrigger: Pass,
    Toolbar: Pass,
    Tooltip: Pass,
    TooltipContent: Pass,
    TooltipTrigger: Pass,
  }
})
vi.mock('@iii-dev/console-ui/hooks', () => ({
  useDebounce: <T>(value: T) => value,
  usePaneState: <T>(_key: string, initial: T) => [initial, () => {}],
  useSplitDrag: () => ({}),
}))
vi.mock('../ContextMenu', async (original) => ({
  ...(await original<typeof import('../ContextMenu')>()),
  useContextMenu: () => ({ open: () => {}, element: null, isOpen: false }),
}))
vi.mock('../use-worktree-ops', async (original) => ({
  ...(await original<typeof import('../use-worktree-ops')>()),
  useWorktreeEpoch: () => 0,
  useWorktreeOps: () => ({ list: null, noteSeq: 0, note: null, noteIsMine: false, busy: false }),
}))
// The IDE's folder is `ide/` in its repository.
const snapshot: RefsSnapshot = { refs: [], head: 'h', shallow: false, prefix: 'ide/', truncated: false, signature: 's' }
vi.mock('../use-git-log', async (original) => ({
  ...(await original<typeof import('../use-git-log')>()),
  useGitLog: (_host: unknown, _root: string, _epoch: number, _active: boolean, filter: LogFilter) => {
    void filter
    return { snapshot, notRepo: false, commits: listed.shas.map((sha) => ({ sha })), graph: null, done: true, loading: false, error: null }
  },
  useCommitDetails: (_h: unknown, _r: unknown, _s: unknown, sha: string | null) => {
    picked.push(sha)
    return { details: null, loading: false, error: null }
  },
  useWorkingDiff: () => ({ files: [], loading: false, error: null }),
}))

type LogProps = Parameters<typeof GitLogTab>[0]


vi.stubGlobal('document', { activeElement: null, body: null })

describe('a commit another page names', () => {
  const props = (sha: string, seq: number) =>
    ({
      host: {},
      root: '/repo',
      ops: { list: null, noteSeq: 0, note: null, busy: false, worktrees: [], removing: null },
      active: true,
      paneKey: 'p',
      focusBranch: null,
      focusCommit: { sha, seq },
      onOpenCommitFile: () => {},
      onOpenCompareFile: () => {},
      onOpenWorkingFile: () => {},
      onOpenRevision: () => {},
    }) as unknown as LogProps

  it('selects it by an abbreviated sha, and an unknown one leaves the log on its head', () => {
    listed.shas = ['h', 'abc1234def', 'fff0000aaa']
    picked.length = 0
    mount(GitLogTab as (props: LogProps) => ReactElement, props('abc1234', 1))
    expect(picked.at(-1)).toBe('abc1234def')

    picked.length = 0
    mount(GitLogTab as (props: LogProps) => ReactElement, props('deadbee', 1))
    expect(picked.at(-1)).toBe('h')
  })
})
