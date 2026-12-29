// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { StoriesPage } from '../src/explorer'

vi.mock('@iii-dev/console-ui', () => {
  const Box = ({ children }: { children: ReactNode }) => <div>{children}</div>
  const Null = () => null
  return {
    PageBody: Box,
    PageHeader: ({ actions }: { actions: ReactNode }) => <div>{actions}</div>,
    PageMain: Box,
    PageShell: Box,
    PageSidebar: Box,
    EmptyState: Null,
    Select: Null,
    SegmentedControl: Null,
    Skeleton: Null,
    IconButton: ({ label, disabled }: { label: string; disabled: boolean }) => (
      <button type="button" disabled={disabled}>{label}</button>
    ),
    uiClasses: {},
    useTheme: () => 'dark',
  }
})

it('keeps folders collapsed and observes once while the remembered tree updates', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const observers: string[] = []
  const tree = { root: { children: [{ kind: 'dir', name: 'app', path: 'app', children: [] }] } }
  let result = Promise.resolve(tree)
  let resolve: (value: typeof tree) => void = () => {}
  const iii = {
    call: async (fn: string) => {
      if (fn === 'stories::workspaces') return { workspaces: [{ name: 'project', lines: [] }] }
      if (fn === 'stories::tree::fs') return result
      throw Error(fn)
    },
    on: () => () => {},
    observe: (_: string, target: string) => {
      observers.push(target)
      return () => observers.splice(observers.indexOf(target), 1)
    },
  }
  const host = { iii } as unknown as Host
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => root.render(<Activity mode={mode}><StoriesPage host={host} tabId="stories" panelSide="left" /></Activity>))
  const button = (label: string) => [...container.querySelectorAll('button')].find((b) => b.textContent === label)!
  try {
    await show('visible')
    await act(async () => button('app').click())
    await show('hidden')
    expect(observers).toHaveLength(0)
    result = new Promise((done) => { resolve = done })
    await show('visible')
    expect(container.textContent).toContain('Updating…')
    expect(button('Rebuild working tree').disabled).toBe(true)
    expect(button('app').getAttribute('aria-expanded')).toBe('false')
    await act(async () => resolve(tree))
    expect(button('Rebuild working tree').disabled).toBe(false)
    expect(button('app').getAttribute('aria-expanded')).toBe('false')
    expect(observers).toHaveLength(3)
    expect(new Set(observers).size).toBe(3)
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
