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
    <button type="button" onClick={() => editDraft('unsaved')}>{draft}</button>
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
  let raw = 'original'
  const iii = {
    call: async (fn: string) => {
      if (fn === 'directory::agents::list') return listing
      if (fn === 'directory::agents::get') return { raw }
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
    raw = 'changed on disk'
    await show('visible')
    expect(observers.size).toBe(3)
    expect(button('Save').disabled).toBe(true)
    await act(async () => resolve(agents))
    expect(button('Save').disabled).toBe(false)
    expect(button('unsaved')).toBeDefined()
    expect(container.textContent).toContain('changed on disk while you were editing')
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
    localStorage.clear()
  }
})
