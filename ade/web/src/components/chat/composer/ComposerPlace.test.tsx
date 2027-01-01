// @vitest-environment jsdom
import { act, type ComponentProps, useEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { removeSavedEngine, upsertSavedEngine } from '@/lib/engines'
import { Composer } from '../Composer'

/**
 * A new chat has where it works in one quiet row under the box; the headline
 * has its folder. Everywhere else both stand on top of the box, if at all.
 */

vi.mock('@/lib/iii-client', () => ({
  // Never answers, so what a test puts in place stands.
  getIiiClient: () => new Promise(() => {}),
}))

const gone = vi.fn()
function Branch() {
  useEffect(() => () => gone(), [])
  return (
    <button type="button" data-branch="">
      main
    </button>
  )
}

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  gone.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  removeSavedEngine('studio')
  vi.unstubAllGlobals()
})

type Props = ComponentProps<typeof Composer>
const show = (props: Partial<Props>) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <Composer
          model="anthropic::claude-sonnet-5-5"
          modelOptions={[]}
          permissionMode="manual"
          showPermissionMode
          thinkingLevel="default"
          showSuggestions
          showWorkingDir
          workingDir="/work/shop"
          projectControls={<Branch />}
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onWorkingDirChange={vi.fn()}
          onSubmit={vi.fn()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const row = () => document.querySelector<HTMLElement>('.composer-context-row')
const strip = () => document.querySelector<HTMLElement>('.composer-tray')
const card = () => document.querySelector<HTMLElement>('.composer-card')
const permissions = (within: Element | null) =>
  within?.querySelectorAll('[aria-label="approval mode"]').length

describe('where a new chat works', () => {
  it('stands under the box, with the branch and the permissions', async () => {
    await show({})
    const under = row()
    if (!under || !card()) throw new Error('no row')
    expect(
      (card() as HTMLElement).compareDocumentPosition(under) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy()
    expect(strip()).toBeNull()
    expect(under.querySelector('[data-branch]')).not.toBeNull()
    expect(under.textContent).toContain('Manual')
    // Its folder is the headline's, and the permissions are in one place only.
    expect(under.querySelector('.hidden')?.textContent).toContain('shop')
    expect(permissions(under)).toBe(1)
    expect(permissions(card())).toBe(0)
  })

  it('lets a new chat have a worktree of its own, and then no branch of the folder', async () => {
    const set = vi.fn()
    const worktreeChoice = { on: false, set, fromRemote: true }
    const choice = () =>
      row()?.querySelector<HTMLElement>('[data-new-chat-worktree]')
    await show({ worktreeChoice })
    expect(choice()?.textContent).toContain('Current checkout')
    const branch = document.querySelector('[data-branch]')
    expect(branch?.closest('.hidden')).toBeNull()
    await show({ worktreeChoice: { ...worktreeChoice, on: true } })
    expect(choice()?.textContent).toContain('New worktree')
    expect(document.querySelector('[data-branch]')).toBe(branch)
    expect(branch?.closest('.hidden')).not.toBeNull()
    expect(gone).not.toHaveBeenCalled()
    await show({})
    expect(choice()).toBeNull()
  })

  // Prevents: a worktree that can't be made, asked for again with every send.
  it('keeps the choice when the first message came back', async () => {
    const worktreeChoice = { on: true, set: vi.fn(), fromRemote: true }
    await show({ worktreeChoice })
    const choice = document.querySelector('[data-new-chat-worktree]')
    await show({ worktreeChoice, showSuggestions: false })
    expect(strip()?.contains(choice)).toBe(true)
    expect(choice?.textContent).toContain('New worktree')
    const branch = document.querySelector('[data-branch]')
    expect(branch?.closest('.hidden')).not.toBeNull()
    await show({
      worktreeChoice: { ...worktreeChoice, on: false },
      showSuggestions: false,
    })
    expect(branch?.closest('.hidden')).toBeNull()
    expect(gone).not.toHaveBeenCalled()
  })

  it('has the permissions without a folder to choose, too', async () => {
    await show({ showWorkingDir: false, workingDir: null })
    expect(row()?.textContent).toContain('Manual')
    expect(row()?.querySelector('[data-branch]')).toBeNull()
  })

  it("says that the folder can't be reached", async () => {
    await show({ workingDirError: "This folder can't be reached." })
    expect(row()?.querySelector('[role="status"]')?.textContent).toBe(
      "This folder can't be reached.",
    )
  })

  // Prevents: a worktree that is made for a chat that never moves there.
  it("keeps a worker's control at work once the chat has started", async () => {
    await show({})
    const branch = document.querySelector('[data-branch]')
    await show({ showSuggestions: false, folderRow: false })
    expect(row()).toBeNull()
    expect(strip()).toBeNull()
    expect(document.querySelector('[data-branch]')).toBe(branch)
    expect(branch?.closest('.hidden')).not.toBeNull()
    expect(permissions(card())).toBe(1)
    // Its first message was refused: both are back, on top of the box.
    await show({ showSuggestions: false })
    expect(strip()?.contains(branch)).toBe(true)
    expect(branch?.closest('.hidden')).toBeNull()
    expect(strip()?.textContent).toContain('shop')
    expect(gone).not.toHaveBeenCalled()
  })

  // Prevents: a branch to choose in a folder that isn't there any more, and a
  // row that stays while the first message is on its way.
  it('is out of sight, still mounted, while the folder is not to be chosen', async () => {
    await show({})
    const branch = document.querySelector('[data-branch]')
    await show({ folderRow: false })
    expect(row()).toBeNull()
    expect(strip()).toBeNull()
    expect(permissions(card())).toBe(1)
    expect(branch?.isConnected).toBe(true)
    expect(branch?.closest('.hidden')).not.toBeNull()
    expect(gone).not.toHaveBeenCalled()
  })

  // Prevents: a first message that works in a folder nobody was shown.
  it('has the folder where the headline has none', async () => {
    const openInHeadline = vi.fn()
    await show({ folderInRow: true, openInHeadline })
    const folder = row()?.querySelector('[data-new-chat-folder]')
    expect(folder?.textContent).toContain('shop')
    expect(folder?.closest('.hidden')).toBeNull()
    await show({
      folderInRow: true,
      openInHeadline,
      folderRequest: { seq: 1, part: 'folder' },
    })
    expect(openInHeadline).not.toHaveBeenCalled()
    expect(document.querySelector('[role="dialog"]')).not.toBeNull()
  })

  it('leads the palette to the headline for the folder, to the row for the branch', async () => {
    const openInHeadline = vi.fn()
    await show({ openInHeadline, folderRequest: undefined })
    await show({ openInHeadline, folderRequest: { seq: 1, part: 'folder' } })
    expect(openInHeadline).toHaveBeenCalledOnce()
    await show({ openInHeadline, folderRequest: { seq: 2, part: 'branch' } })
    await act(() => new Promise((resolve) => requestAnimationFrame(resolve)))
    expect(openInHeadline).toHaveBeenCalledOnce()
    expect(document.activeElement?.hasAttribute('data-branch')).toBe(true)
  })

  // Prevents: two pickers for who answers, or none.
  it('has who answers in the box, and at the end of the strip after that', async () => {
    const harnessPicker = <button type="button">Claude Code</button>
    await show({ harnessPicker })
    expect(row()?.textContent).not.toContain('Claude Code')
    expect(card()?.textContent).toContain('Claude Code')
    await show({ harnessPicker, showSuggestions: false })
    expect(strip()?.textContent).toContain('Claude Code')
    expect(card()?.textContent).not.toContain('Claude Code')
  })

  it('names the machine only when there are several', async () => {
    await show({})
    expect(row()?.querySelector('[data-new-chat-machine]')).toBeNull()
    await act(async () => root.unmount())
    vi.stubGlobal('fetch', async () =>
      Response.json({ engine_url: 'ws://127.0.0.1:49134' }),
    )
    upsertSavedEngine({
      id: 'studio',
      name: 'Studio',
      url: 'ws://studio.example:49134',
      addedAt: 1,
    })
    root = createRoot(document.body.appendChild(document.createElement('div')))
    await show({})
    expect(
      row()
        ?.querySelector('[data-new-chat-machine]')
        ?.getAttribute('aria-label'),
    ).toBe('Machine: Local engine. Switch machine')
  })
})
