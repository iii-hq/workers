// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { FormContext } from './browser'
import { DirectoryPage } from './index'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children }: { children: ReactNode }) => <div>{children}</div>
  const Null = () => null
  return {
    PageShell: Box,
    PageHeader: Null,
    PageSidebar: Box,
    ShadcnButton: 'button',
    ShadcnKbd: Null,
    ShadcnKbdGroup: Null,
    ShadcnSkeleton: Null,
    ShadcnDropdownMenu: Null,
    ShadcnDropdownMenuTrigger: Null,
    ShadcnDropdownMenuContent: Null,
    ShadcnDropdownMenuGroup: Null,
    ShadcnDropdownMenuItem: Null,
    Tooltip: Null,
    TooltipContent: Null,
    TooltipTrigger: Null,
    ConfirmDialog: Null,
    useConfirm: () => ({}),
  }
})
vi.mock('./agent-fields', () => ({
  AgentForm: ({ draft, editDraft }: FormContext) => (
    <button type="button" onClick={() => editDraft('---\nname: Lead\n---\nunsaved')}>{draft.split('\n').at(-1)}</button>
  ),
  AgentFormSkeleton: () => null,
}))

it('keeps a draft while resuming the three lists and reading changed files', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const observers = new Set<string>()
  const agents = { agents: [{ id: 'lead', name: 'Lead', description: '', modified_at: '' }] }
  let listing = Promise.resolve(agents)
  let resolve: (value: typeof agents) => void = () => {}
  const size = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 400, 600))
  const get = vi.fn().mockResolvedValue({ raw: 'original', sha256: 'first' })
  const update = vi.fn().mockResolvedValue({ id: 'lead' })
  let failList = false
  const iii = {
    call: async (fn: string, input: unknown) => {
      if (fn === 'directory::agents::list' && failList) throw Error('List unavailable')
      if (fn === 'directory::agents::list') return listing
      if (fn === 'directory::agents::get') return get()
      if (fn === 'directory::agents::update') return update(input)
      if (fn === 'directory::skills::list') return { skills: [] }
      if (fn === 'directory::kits::list') return { kits: [], pending: [], attention: 0 }
      throw Error(fn)
    },
    on: () => () => {},
    observe: (source: string) => {
      observers.add(source)
      return () => observers.delete(source)
    },
  }
  const host = { iii } as unknown as Host
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => root.render(<Activity mode={mode}><DirectoryPage host={host} /></Activity>))
  const button = (label: string) => [...container.querySelectorAll('button')].find((b) => b.textContent === label)!
  try {
    await show('visible')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-dir-row]')!.click())
    await act(async () => button('original').click())
    await show('hidden')
    expect(observers.size).toBe(0)
    listing = new Promise((done) => { resolve = done })
    let reject: (reason: Error) => void = () => {}
    const pendingFile = new Promise<never>((_, fail) => {
      reject = fail
    })
    get.mockClear().mockReturnValue(pendingFile)
    await show('visible')
    expect(observers.size).toBe(3)
    expect(get).not.toHaveBeenCalled()
    expect(button('Save').disabled).toBe(true)
    await act(async () => resolve(agents))
    expect(get).toHaveBeenCalledTimes(1)
    expect(button('Save').disabled).toBe(true)
    const shortcut = () => {
      button('unsaved').dispatchEvent(new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true }))
    }
    await act(async () => shortcut())
    expect(update).not.toHaveBeenCalled()
    await act(async () => reject(Error('File unavailable')))
    expect(button('Save').disabled).toBe(true)
    expect(button('unsaved')).toBeDefined()
    get.mockResolvedValue({ raw: 'changed on disk', sha256: 'second' })
    await act(async () => button('Try again').click())
    expect(container.textContent).toContain('changed on disk while you were editing')
    expect(button('Save').disabled).toBe(true)
    await act(async () => button('Keep my edits').click())
    expect(button('Save').disabled).toBe(false)
    await show('hidden')
    failList = true
    await show('visible')
    expect(container.textContent).toContain('List unavailable')
    failList = false
    await act(async () => button('Try again').click())
    expect(button('unsaved')).toBeDefined()
    await act(async () => shortcut())
    expect(update).toHaveBeenCalledWith(expect.objectContaining({ id: 'lead', expected_sha256: 'second' }))
  } finally {
    size.mockRestore()
    act(() => root.unmount())
    vi.unstubAllGlobals()
    localStorage.clear()
  }
})
