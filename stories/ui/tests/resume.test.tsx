// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { StoriesPage } from '../src/explorer'
import type { BuildEvent } from '../src/shared'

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
    Button: 'button',
    StatusPanel: ({ headline }: { headline: string }) => <div>{headline}</div>,
    Select: ({ 'aria-label': label, onChange, options }: {
      'aria-label': string
      onChange: (name: string) => void
      options: { value: string }[]
    }) => label === 'Workspace'
      ? options.map(({ value }) => (
          <button key={value} type="button" onClick={() => onChange(value)}>{value}</button>
        ))
      : null,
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

it('clears the build banner when switching workspaces', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  let build!: (event: BuildEvent) => void
  const iii = {
    call: async (fn: string) => {
      if (fn === 'stories::workspaces') return { workspaces: [{ name: 'one', lines: [] }, { name: 'two', lines: [] }] }
      if (fn === 'stories::tree::fs') return { root: { children: [] } }
      throw Error(fn)
    },
    on: (id: string, handler: typeof build) => {
      if (id === 'iii::stories-ui::build') build = handler
      return () => {}
    },
    observe: () => () => {},
  }
  const host = { iii } as unknown as Host
  const select = (name: string) =>
    act(async () => [...container.querySelectorAll('button')].find((b) => b.textContent === name)!.click())
  const event = { workspace: 'one', build_id: '1', line: 'worktree' }
  try {
    await act(async () => root.render(<StoriesPage host={host} tabId="build" panelSide="left" />))
    act(() => build({ ...event, at: '1', status: 'running' }))
    expect(container.textContent).toContain('Building')
    await select('two')
    act(() => build({ ...event, at: '2', status: 'done' }))
    await select('one')
    expect(container.textContent).not.toContain('Building')
    expect(container.querySelector('[data-unmount-when-left]')).toBeNull()
  } finally {
    act(() => root.unmount())
    localStorage.removeItem('stories:workspace:build')
    vi.unstubAllGlobals()
  }
})
