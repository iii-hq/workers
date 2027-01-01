// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { DirectoryPicker } from './DirectoryPicker'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const folders = vi.hoisted(() => ({
  listSavedFolders: vi.fn(),
  upsertSavedFolder: vi.fn(),
  deleteSavedFolder: vi.fn(),
}))
vi.mock('@/lib/backend/folders', () => folders)
const validate = vi.hoisted(() => vi.fn())
vi.mock('@/lib/working-dir', async (original) => ({
  ...(await original<typeof import('@/lib/working-dir')>()),
  validateWorkspaceDir: validate,
}))
const listWorktrees = vi.hoisted(() => vi.fn())
vi.mock('@/lib/worktrees', async (original) => ({
  ...(await original<typeof import('@/lib/worktrees')>()),
  listWorktrees,
}))

const saved = [
  { path: '/srv/web', name: 'web', last_used_at: 3 },
  { path: '/srv/acme-mobile/web', name: 'web', last_used_at: 2 },
  { path: '/srv/docs', name: 'docs', last_used_at: 1 },
]

let root: Root
const onChange = vi.fn()
const onPick = vi.fn()

beforeEach(async () => {
  // A phone: every width query asks about a narrow screen.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('max-width'),
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  folders.listSavedFolders.mockResolvedValue(saved)
  folders.deleteSavedFolder.mockResolvedValue(undefined)
  listWorktrees.mockResolvedValue([])
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <DirectoryPicker
        value="/srv/web"
        onChange={onChange}
        triggerAppearance="chip"
        worktrees={{ enabled: true, onPick }}
      />,
    ),
  )
  await click('select folder, current folder: web')
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.clearAllMocks()
})

const dialog = () => document.body.querySelector('[role="dialog"]')
async function click(name: string) {
  const target = [
    ...document.body.querySelectorAll<HTMLElement>('button,[role="menuitem"]'),
  ].find(
    (el) => el.getAttribute('aria-label') === name || el.textContent === name,
  )
  if (!target) throw new Error(`no control named ${name}`)
  await act(async () => target.click())
}
async function type(text: string) {
  const field = dialog()?.querySelector('input') as HTMLInputElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('the folder sheet on a phone', () => {
  it('keeps rename and forget behind one button per folder', async () => {
    expect(dialog()?.textContent).toContain('Choose a folder')
    expect(document.body.querySelector('[aria-label^="Rename"]')).toBeNull()
    await click('More for docs')
    await click('Forget this folder')
    expect(folders.deleteSavedFolder).toHaveBeenCalledWith('/srv/docs')
    await click('More for web')
    await click('Rename')
    expect(
      document.body.querySelector('[aria-label="Name for /srv/web"]'),
    ).not.toBeNull()
  })

  it('says which folder was refused and why', async () => {
    validate.mockResolvedValue({
      ok: false,
      error: 'not found, or not accessible',
    })
    await type('/srv/apps/legacy-billing')
    await click('Use /srv/apps/legacy-billing')
    const notice = dialog()?.querySelector('[role="alert"]')?.textContent
    expect(notice).toContain("Can't use this folder")
    expect(notice).toContain('/srv/apps/legacy-billing')
    expect(notice).toContain('Not found, or not accessible.')
    expect(onChange).not.toHaveBeenCalled()
  })

  it('a worktree says its state in words, and one that is gone stays shut', async () => {
    const worktree = {
      repo_path: '/srv/web',
      status: {
        clean: false,
        ahead: 2,
        behind: 0,
        staged: 0,
        unstaged: 1,
        untracked: 0,
        conflicted: 0,
        unpushed: 0,
        in_rebase: false,
      },
    }
    listWorktrees.mockResolvedValue([
      {
        ...worktree,
        worktree_id: 'wt_4f2a',
        path: '/wt/retry',
        branch: 'feat/retry',
        lifecycle: 'land-blocked',
      },
      {
        ...worktree,
        worktree_id: 'wt_9c1d',
        path: '/wt/old',
        branch: 'feat/old',
        lifecycle: 'orphaned',
        status: null,
      },
    ])
    await click('Worktrees')
    const row = (branch: string) =>
      [...(dialog()?.querySelectorAll('button') ?? [])].find((b) =>
        b.textContent?.includes(branch),
      )
    expect(row('feat/retry')?.textContent).toBe(
      'feat/retry4f2a · 2 ahead · uncommitted changesLand blocked',
    )
    expect(row('feat/old')?.disabled).toBe(true)
    expect(row('feat/old')?.textContent).toContain('folder is gone')
    validate.mockResolvedValue({ ok: true, path: '/wt/retry' })
    folders.upsertSavedFolder.mockResolvedValue(saved[0])
    await act(async () => row('feat/retry')?.click())
    expect(onPick).toHaveBeenCalledOnce()
    expect(onChange).toHaveBeenCalledWith('/wt/retry')
  })
})
