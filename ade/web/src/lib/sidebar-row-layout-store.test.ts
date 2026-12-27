// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  isDefaultSidebarRowLayout,
  moveSidebarRowToken,
  type SidebarRowLayout,
  type SidebarRowLine,
} from './sidebar-row-layout'
import {
  AGENT_ROW_LAYOUT_KEY,
  keepAgentRows,
  readSidebarRowLayout,
  resetSidebarRowLayout,
  SIDEBAR_ROW_LAYOUT_KEY,
  saveSidebarRowLayout,
  takeAgentRows,
  takenAgentRowChanges,
  undoAgentRows,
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

describe("an agent's arrangement", () => {
  const hiding = (id: string) =>
    moveSidebarRowToken(readSidebarRowLayout(), id, 'hidden', 0)
  const hidden = () => ids(seen.at(-1), 'hidden')
  const undoable = () =>
    JSON.parse(localStorage.getItem(AGENT_ROW_LAYOUT_KEY) ?? '{}').rows != null
  /** Another tab wrote one of the two keys; this one hears of it. */
  const elsewhere = (key: string, value: string) => {
    localStorage.setItem(key, value)
    window.dispatchEvent(new StorageEvent('storage', { key }))
  }
  /** As after a reload: nothing but the storage is left. */
  const reload = async () => {
    vi.resetModules()
    return import('./sidebar-row-layout-store')
  }

  beforeEach(() => {
    act(() => {
      localStorage.clear()
      window.dispatchEvent(new StorageEvent('storage', { key: null }))
      saveSidebarRowLayout(timeHidden())
    })
  })

  it('lies over the person’s, and Undo is back at it after any number of changes', async () => {
    const own = localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)
    act(() => takeAgentRows('one', hiding('issues')))
    act(() => takeAgentRows('two', hiding('agents')))
    expect(hidden()).toEqual(['agents', 'issues', 'time'])
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBe(own)

    const page = await reload()
    expect(ids(page.readSidebarRowLayout(), 'hidden')).toEqual(hidden())
    page.undoAgentRows()
    expect(ids(page.readSidebarRowLayout(), 'hidden')).toEqual(['time'])
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBe(own)
    // Which changes it took stays, or the next ring would bring them again.
    expect(page.takenAgentRowChanges()).toEqual(['one', 'two'])
  })

  it('can be iii’s own over what the person arranged', () => {
    act(() => takeAgentRows('one', DEFAULT_SIDEBAR_ROW_LAYOUT))
    expect(hidden()).toEqual([])
    act(() => undoAgentRows())
    expect(hidden()).toEqual(['time'])
  })

  it('becomes the person’s when they keep it, without drawing the rows again', () => {
    act(() => takeAgentRows('one', hiding('issues')))
    const shown = readSidebarRowLayout()
    act(() => keepAgentRows())
    expect(undoable()).toBe(false)
    expect(seen.at(-1)).toBe(shown)
    expect(readSidebarRowLayout()).toBe(shown)
    act(() => undoAgentRows())
    expect(hidden()).toEqual(['issues', 'time'])
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toContain('issues')
  })

  it('is stored as the person’s before it ends, for the tabs that listen', () => {
    act(() => takeAgentRows('one', hiding('issues')))
    const written = vi.spyOn(Storage.prototype, 'setItem')
    act(() => keepAgentRows())
    expect(written.mock.calls.map(([key]) => key)).toEqual([
      SIDEBAR_ROW_LAYOUT_KEY,
      AGENT_ROW_LAYOUT_KEY,
    ])
  })

  it('takes what the person arranges on top of it, and Undo is still back before both', () => {
    const own = localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)
    act(() => takeAgentRows('one', hiding('issues')))
    act(() => saveSidebarRowLayout(hiding('agents')))
    expect(hidden()).toEqual(['agents', 'issues', 'time'])
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBe(own)
    act(() => undoAgentRows())
    expect(hidden()).toEqual(['time'])

    act(() => takeAgentRows('two', hiding('issues')))
    act(() => saveSidebarRowLayout(hiding('agents')))
    act(() => keepAgentRows())
    expect(undoable()).toBe(false)
    expect(hidden()).toEqual(['agents', 'issues', 'time'])
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toContain('agents')
  })

  it('ends with Reset, which is iii’s own and not what the person had', () => {
    act(() => takeAgentRows('one', hiding('issues')))
    act(() => resetSidebarRowLayout())
    expect(undoable()).toBe(false)
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBeNull()
    expect(isDefaultSidebarRowLayout(readSidebarRowLayout())).toBe(true)
  })

  it('has no Undo where it looks like the person’s own', () => {
    act(() => takeAgentRows('one', readSidebarRowLayout()))
    expect(undoable()).toBe(false)
    expect(takenAgentRowChanges()).toEqual(['one'])
    // Put back by an agent, or by the person's own hand.
    for (const back of [
      () => takeAgentRows('three', timeHidden()),
      () => saveSidebarRowLayout(timeHidden()),
    ]) {
      act(() => takeAgentRows('two', hiding('issues')))
      expect(undoable()).toBe(true)
      act(back)
      expect(undoable()).toBe(false)
      expect(hidden()).toEqual(['time'])
    }
  })

  it('stays one object while a change changes nothing', () => {
    act(() => takeAgentRows('two', hiding('issues')))
    const shown = readSidebarRowLayout()
    act(() => takeAgentRows('three', shown))
    expect(undoable()).toBe(true)
    // The list has hundreds of rows to draw.
    expect(readSidebarRowLayout()).toBe(shown)
    expect(seen.at(-1)).toBe(shown)
  })

  it('is kept over what another tab stored while nothing here listened', () => {
    act(() => takeAgentRows('one', hiding('issues')))
    unmount()
    keepAgentRows()
    const kept = localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)
    // Reset in another tab, and then the same arrangement by an agent again.
    localStorage.removeItem(SIDEBAR_ROW_LAYOUT_KEY)
    const again = moveSidebarRowToken(timeHidden(), 'issues', 'hidden', 0)
    takeAgentRows('two', again)
    keepAgentRows()
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBe(kept)
    mount()
    expect(hidden()).toEqual(['issues', 'time'])
  })

  it('comes and goes with another tab', () => {
    const rows = { top: ['time', 'title'] }
    act(() =>
      elsewhere(AGENT_ROW_LAYOUT_KEY, JSON.stringify({ taken: ['a'], rows })),
    )
    expect(ids(seen.at(-1), 'top')?.slice(0, 2)).toEqual(['time', 'title'])
    // Kept there: the person's comes first, and nothing jumps in between.
    seen = []
    act(() => elsewhere(SIDEBAR_ROW_LAYOUT_KEY, JSON.stringify(rows)))
    act(() =>
      elsewhere(
        AGENT_ROW_LAYOUT_KEY,
        JSON.stringify({ taken: ['a'], rows: null }),
      ),
    )
    for (const layout of seen)
      expect(ids(layout, 'top')?.slice(0, 2)).toEqual(['time', 'title'])
    expect(readSidebarRowLayout()).toBe(seen.at(-1))
  })

  it('is read fresh in a window that shows no list', () => {
    unmount()
    readSidebarRowLayout()
    localStorage.setItem(
      SIDEBAR_ROW_LAYOUT_KEY,
      JSON.stringify({ top: ['agents'] }),
    )
    expect(ids(readSidebarRowLayout(), 'top')?.[0]).toBe('agents')
    mount()
  })

  it('works for the visit when nothing can be stored', () => {
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })
    act(() => takeAgentRows('one', hiding('issues')))
    expect(hidden()).toEqual(['issues', 'time'])
    expect(readSidebarRowLayout()).toBe(seen.at(-1))
    expect(takenAgentRowChanges()).toEqual(['one'])
    act(() => undoAgentRows())
    expect(hidden()).toEqual(['time'])
    act(() => takeAgentRows('two', hiding('agents')))
    act(() => keepAgentRows())
    act(() => undoAgentRows())
    expect(hidden()).toEqual(['agents', 'time'])
  })

  it('comes out of the storage only as an arrangement', () => {
    for (const broken of ['{', '7', '{"rows":7}', '{"rows":"top","taken":7}']) {
      act(() => elsewhere(AGENT_ROW_LAYOUT_KEY, broken))
      expect(hidden(), broken).toEqual(['time'])
    }
  })
})
