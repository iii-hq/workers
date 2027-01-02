// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  foldAllGroups,
  mergeOrder,
  moveSection,
  resetFoldedGroups,
  revealGroup,
  setSectionHidden,
  useHiddenSections,
} from './context-groups'

const kept = (): string[] =>
  JSON.parse(window.localStorage.getItem('iii-context-order') ?? '[]')

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
})

describe('context section order', () => {
  it('puts each missing id back after the one it followed', () => {
    expect(
      mergeOrder(['links', 'project'], ['project', 'tickets', 'links']),
    ).toEqual(['links', 'project', 'tickets'])
    expect(mergeOrder(['b'], ['a', 'b'])).toEqual(['a', 'b'])
  })

  it("keeps a worker's place while its section is away", () => {
    window.localStorage.setItem(
      'iii-context-order',
      JSON.stringify(['project', 'sentinel-errors', 'links']),
    )
    resetFoldedGroups()
    // Sentinel is not connected: the panel shows Project and Links.
    moveSection(['project', 'links'], 'links', { before: 'project' })
    expect(kept()).toEqual(['links', 'project', 'sentinel-errors'])
  })

  it('reads a stored Triggers group as Observers', () => {
    window.localStorage.setItem(
      'iii-context-order',
      JSON.stringify(['triggers', 'project']),
    )
    resetFoldedGroups()
    moveSection(['observers', 'project'], 'project', { before: 'observers' })
    expect(kept()).toEqual(['project', 'observers'])
  })

  it('moves after a neighbour', () => {
    moveSection(['project', 'tickets', 'links'], 'project', { after: 'links' })
    expect(kept()).toEqual(['tickets', 'links', 'project'])
  })
})

describe('fold all', () => {
  const folded = (): string[] =>
    JSON.parse(window.localStorage.getItem('iii-context-collapsed') ?? '[]')

  it("keeps an absent worker section's fold state", () => {
    window.localStorage.setItem(
      'iii-context-collapsed',
      JSON.stringify(['workflow-runs']),
    )
    resetFoldedGroups()
    // The workflow worker is down: its section is not on screen.
    foldAllGroups(true, ['project', 'links'])
    expect(folded()).toEqual(['workflow-runs', 'project', 'links'])
    foldAllGroups(false, ['project', 'links'])
    expect(folded()).toEqual(['workflow-runs'])
  })
})

describe('Agents and Sidechats, now one section', () => {
  const KEY = 'iii-context-hidden'
  const hidden = (): string[] =>
    JSON.parse(window.localStorage.getItem(KEY) ?? '[]')
  /** Read the list as a new page does, with `before` stored. */
  const load = (before: string[]) => {
    window.localStorage.setItem(KEY, JSON.stringify(before))
    resetFoldedGroups()
    revealGroup('nothing')
    return hidden()
  }

  it('comes back for somebody who hid Agents and used Sidechats', () => {
    expect(load(['subagents', 'links'])).toEqual(['links'])
  })

  it('stays hidden where both were', () => {
    expect(load(['subagents', 'sidechats'])).toEqual(['subagents'])
  })

  it('keeps the rest hidden when the browser stores nothing more', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    window.localStorage.setItem(KEY, JSON.stringify(['subagents', 'links']))
    resetFoldedGroups()
    const full = vi
      .spyOn(Storage.prototype, 'setItem')
      .mockImplementation(() => {
        throw new DOMException('full', 'QuotaExceededError')
      })
    let shown: ReadonlySet<string> = new Set()
    const root = createRoot(document.createElement('div'))
    const Hidden = () => {
      shown = useHiddenSections()
      return null
    }
    act(() => root.render(createElement(Hidden)))
    act(() => root.unmount())
    full.mockRestore()
    vi.unstubAllGlobals()
    expect([...shown]).toEqual(['links'])
  })

  it('stays hidden once somebody hides the new section', () => {
    load([])
    setSectionHidden('subagents', true)
    expect(load(hidden())).toEqual(['subagents'])
  })

  it('stays hidden also when only the list could be stored before', () => {
    const store = Storage.prototype.setItem
    const full = vi
      .spyOn(Storage.prototype, 'setItem')
      .mockImplementation(function (this: Storage, key, value) {
        if (key !== KEY) throw new DOMException('full', 'QuotaExceededError')
        store.call(this, key, value)
      })
    load(['subagents', 'links'])
    full.mockRestore()
    setSectionHidden('subagents', true)
    expect(load(hidden())).toEqual(['links', 'subagents'])
  })
})
