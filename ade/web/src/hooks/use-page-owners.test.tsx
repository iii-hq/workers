// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { registerExtPage } from '@/lib/ui-slots'
import type { WorkspaceLayoutValue } from '@/lib/workspace-layout'
import { usePageOwners, withPageOwners } from './use-page-owners'

const page = (id: string, belongsTo?: 'chat' | 'workspace') => ({
  id,
  belongsTo,
})

it('keeps what every page says of itself, and the rest of the layout', () => {
  const layout = { tabs: [], pageOwners: { 'ext:gone': 'chat' } }
  const next = withPageOwners(layout, [
    page('notes', 'chat'),
    page('browser', 'workspace'),
    page('board'),
  ])
  expect(next).toEqual({
    tabs: [],
    pageOwners: {
      'ext:gone': 'chat',
      'ext:notes': 'chat',
      'ext:browser': 'workspace',
    },
  })
  expect(withPageOwners(next, [page('notes', 'chat')])).toBe(next)
})

it('forgets what a page no longer says, and reads a damaged note as none', () => {
  const said = { pageOwners: { 'ext:notes': 'chat' } }
  expect(withPageOwners(said, [page('notes')])).toEqual({ pageOwners: {} })
  const damaged = { pageOwners: ['chat'] }
  expect(withPageOwners(damaged, [])).toBe(damaged)
  expect(withPageOwners(damaged, [page('notes', 'chat')])).toEqual({
    pageOwners: { 'ext:notes': 'chat' },
  })
})

let root: Root
let layout: WorkspaceLayoutValue | null
const write = vi.fn(
  (change: (l: WorkspaceLayoutValue) => WorkspaceLayoutValue) => {
    layout = change(layout ?? {})
  },
)
function Probe() {
  usePageOwners(layout, write)
  return null
}
const render = () => act(async () => root.render(<Probe />))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  write.mockClear()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('writes once the layout is read, and again only for a page that registers', async () => {
  const off: (() => void)[] = []
  const register = (id: string, belongsTo?: 'chat' | 'workspace') =>
    act(async () => {
      off.push(
        registerExtPage({
          id,
          title: id,
          belongsTo,
          scope: 'test',
          path: `${id}.js`,
          render: () => null,
        }),
      )
    })
  layout = null
  await render()
  await register('notes', 'chat')
  expect(write).not.toHaveBeenCalled()

  layout = {}
  await render()
  expect(layout).toEqual({ pageOwners: { 'ext:notes': 'chat' } })
  expect(write).toHaveBeenCalledTimes(1)

  // Another browser, with an older version of the page, says otherwise.
  layout = { pageOwners: { 'ext:notes': 'workspace' } }
  await render()
  expect(write).toHaveBeenCalledTimes(1)

  // A page that says nothing changes nothing about itself, but the one that is
  // here is right again.
  await register('board')
  expect(layout).toEqual({ pageOwners: { 'ext:notes': 'chat' } })
  await act(async () => {
    for (const stop of off) stop()
  })
  expect(layout).toEqual({ pageOwners: { 'ext:notes': 'chat' } })
  expect(write).toHaveBeenCalledTimes(2)
})
