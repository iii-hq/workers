// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { BUILT_IN_CATALOG, harnessEntry } from '@/lib/harnesses'
import { PlaceSheet, type PlaceSheetProps } from './PlaceSheet'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

vi.mock('@/lib/backend/folders', () => ({
  listSavedFolders: vi.fn().mockResolvedValue([]),
  upsertSavedFolder: vi.fn(),
  deleteSavedFolder: vi.fn(),
}))
const copy = vi.hoisted(() => vi.fn().mockResolvedValue(true))
vi.mock('@/lib/clipboard', () => ({ copyTextToClipboard: copy }))

let root: Root
beforeEach(() => {
  window.matchMedia ??= ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  copy.mockClear()
})

async function open(props: Partial<PlaceSheetProps>) {
  await act(async () =>
    root.render(
      <PlaceSheet
        open
        onOpenChange={vi.fn()}
        folder="/srv/apps/api"
        branch="feat/retry-policy"
        harness={harnessEntry(BUILT_IN_CATALOG, 'iii')}
        {...props}
      />,
    ),
  )
}
const button = (name: string) =>
  document.body.querySelector<HTMLButtonElement>(`[aria-label="${name}"]`)
const labels = () =>
  [...document.body.querySelectorAll('dt')].map((dt) => dt.textContent)

describe('PlaceSheet', () => {
  it('names where the chat runs and nothing it was not told', async () => {
    await open({})
    expect(labels()).toEqual(['Folder', 'Branch', 'Harness'])
    expect(document.body.textContent).toContain('feat/retry-policy')
    // Read-only without a way to change it.
    expect(document.body.textContent).not.toContain('Change…')
  })

  it('copies the whole path, not the one shown', async () => {
    await open({})
    await act(async () => button('Copy folder path')?.click())
    expect(copy).toHaveBeenCalledWith('/srv/apps/api')
    await act(async () => button('Copy branch name')?.click())
    expect(copy).toHaveBeenLastCalledWith('feat/retry-policy')
  })

  it('changes the folder through the folder picker', async () => {
    await open({ folderChange: { onChange: vi.fn() } })
    const change = button('Change folder, current folder: api')
    expect(change?.textContent).toBe('Change…')
    await act(async () => change?.click())
    expect(
      document.body.querySelector('input[name="directory-search"]'),
    ).not.toBeNull()
  })

  it('offers each row its one action', async () => {
    const onProject = vi.fn()
    const onAgent = vi.fn()
    const onCompacts = vi.fn()
    await open({
      project: null,
      onProject,
      agent: 'Default',
      onAgent,
      compacts: "At the model's limit",
      onCompacts,
    })
    expect(labels()).toEqual([
      'Project',
      'Folder',
      'Branch',
      'Harness',
      'Agent',
      'Compacts',
    ])
    await act(async () => button('Choose a project')?.click())
    await act(async () => button('Open Default')?.click())
    await act(async () => button('Change when this chat compacts')?.click())
    expect(onProject).toHaveBeenCalledOnce()
    expect(onAgent).toHaveBeenCalledOnce()
    expect(onCompacts).toHaveBeenCalledOnce()
  })
})
