// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  isDefaultSidebarRowLayout,
  moveSidebarRowToken,
  type SidebarRowLayout,
  type SidebarRowLine,
} from './sidebar-row-layout'
import {
  readSidebarRowLayout,
  SIDEBAR_ROW_LAYOUT_KEY,
  saveSidebarRowLayout,
  useSidebarRowLayout,
} from './sidebar-row-layout-store'

const ids = (layout: SidebarRowLayout | undefined, line: SidebarRowLine) =>
  layout?.[line].map((token) => token.id)

/** What another tab does: writes the store, and the browser tells this one. */
function writtenElsewhere(value: string | null) {
  if (value === null) localStorage.removeItem(SIDEBAR_ROW_LAYOUT_KEY)
  else localStorage.setItem(SIDEBAR_ROW_LAYOUT_KEY, value)
  window.dispatchEvent(
    new StorageEvent('storage', { key: SIDEBAR_ROW_LAYOUT_KEY }),
  )
}

const timeHidden = () =>
  moveSidebarRowToken(DEFAULT_SIDEBAR_ROW_LAYOUT, 'time', 'hidden', 0)

let seen: SidebarRowLayout[] = []
let unmount: () => void
const mount = () => {
  const root = createRoot(document.createElement('div'))
  act(() => root.render(createElement(Probe)))
  unmount = () => act(() => root.unmount())
}

function Probe() {
  seen.push(useSidebarRowLayout())
  return null
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  seen = []
  mount()
  act(() => writtenElsewhere(null))
})
afterEach(() => {
  unmount()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('starts on the default and stores nothing for it', () => {
  expect(isDefaultSidebarRowLayout(readSidebarRowLayout())).toBe(true)
  act(() => saveSidebarRowLayout(timeHidden()))
  expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toContain('time')
  act(() => saveSidebarRowLayout(DEFAULT_SIDEBAR_ROW_LAYOUT))
  expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBeNull()
})

it('reaches everyone who reads it, from this tab and from another', () => {
  act(() => saveSidebarRowLayout(timeHidden()))
  expect(ids(seen.at(-1), 'hidden')).toContain('time')
  act(() => writtenElsewhere(JSON.stringify({ top: ['time', 'title'] })))
  expect(ids(seen.at(-1), 'top')?.slice(0, 2)).toEqual(['time', 'title'])
  // The same object until it changes, or every row would draw again.
  expect(readSidebarRowLayout()).toBe(seen.at(-1))
})

it('does not miss what another tab wrote while nothing here showed it', () => {
  act(() => saveSidebarRowLayout(timeHidden()))
  unmount()
  writtenElsewhere(JSON.stringify({ top: ['time', 'title'] }))
  mount()
  expect(ids(seen.at(-1), 'top')?.slice(0, 2)).toEqual(['time', 'title'])
})

it('gives a list that opens one layout, not a second one like it', () => {
  act(() => saveSidebarRowLayout(timeHidden()))
  unmount()
  seen = []
  mount()
  expect(new Set(seen).size).toBe(1)
})

it('reads the default from something it cannot use', () => {
  for (const broken of ['{', '7', 'null', '{"top":"title"}', '{"top":[1]}']) {
    act(() => writtenElsewhere(broken))
    expect(isDefaultSidebarRowLayout(readSidebarRowLayout()), broken).toBe(true)
  }
})

it('keeps items iii has no data for where a layout has them', () => {
  act(() =>
    writtenElsewhere(JSON.stringify({ top: ['environment:compact', 'title'] })),
  )
  act(() =>
    saveSidebarRowLayout(
      moveSidebarRowToken(readSidebarRowLayout(), 'time', 'hidden', 0),
    ),
  )
  expect(
    JSON.parse(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY) ?? '{}').top[0],
  ).toBe('environment:compact')
})

it('lasts the visit when nothing can be stored', () => {
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('full')
  })
  act(() => saveSidebarRowLayout(timeHidden()))
  expect(ids(readSidebarRowLayout(), 'hidden')).toContain('time')
  // Settings closes before a list opens.
  unmount()
  mount()
  expect(ids(seen.at(-1), 'hidden')).toContain('time')
})

it('draws a list once where the store cannot be read', () => {
  unmount()
  for (const method of ['getItem', 'setItem', 'removeItem'] as const)
    vi.spyOn(Storage.prototype, method).mockImplementation(() => {
      throw new Error('blocked')
    })
  seen = []
  mount()
  expect(new Set(seen).size).toBe(1)
  act(() => saveSidebarRowLayout(timeHidden()))
  unmount()
  seen = []
  mount()
  expect(new Set(seen).size).toBe(1)
  expect(ids(seen.at(-1), 'hidden')).toContain('time')
})
