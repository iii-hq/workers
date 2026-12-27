// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { loadPaneChat, savePaneChat } from '@/lib/chat-pane-selection'
import { WindowLayout } from '@/lib/window-layout'
import type { WorkspaceLayoutValue } from '@/lib/workspace-layout'
import { parseWorkspaceTabs, tabPaneIds } from '@/lib/workspace-tabs'

function memoryStorage(from: Record<string, string> = {}) {
  const values = new Map(Object.entries(from))
  return {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => void values.set(key, value),
    removeItem: (key: string) => void values.delete(key),
    copy: () => memoryStorage(Object.fromEntries(values)),
  }
}
type Session = ReturnType<typeof memoryStorage>

/** The ADE worker's one stored layout. */
let stored: WorkspaceLayoutValue | null
let reads = 0
let writes = 0

const conflict = () =>
  Object.assign(new Error('moved'), { code: 'WORKSPACE_CONFLICT' })

/** One browser tab. Only one of them runs at a time here. */
class Window {
  layout: WindowLayout
  constructor(
    readonly id: string,
    readonly session: Session = memoryStorage(),
  ) {
    this.enter()
    this.layout = new WindowLayout({
      windowId: async () => id,
      readStored: async () => {
        reads += 1
        return structuredClone(stored)
      },
      writeStored: async (value, base) => {
        writes += 1
        if ((base.revision ?? 0) !== (stored?.revision ?? 0)) throw conflict()
        stored = {
          ...structuredClone(value),
          revision: Number(stored?.revision ?? 0) + 1,
        }
      },
    })
  }
  enter() {
    vi.stubGlobal('sessionStorage', this.session)
  }
  /** What the writer does for a change, or for just using the window. */
  async change(
    update: (value: WorkspaceLayoutValue) => WorkspaceLayoutValue = (v) => v,
  ) {
    this.enter()
    const base = (await this.layout.readForWrite()) ?? {}
    const next = update(base)
    await this.layout.write(next, base)
    this.layout.keep(next)
  }
  async show(): Promise<WorkspaceLayoutValue> {
    this.enter()
    const value = (await this.layout.read()) ?? {}
    this.layout.keep(value)
    return value
  }
  close() {
    this.enter()
    this.layout.mark(true)
  }
}

const tab = (id: string, screens: string[]) => ({
  id,
  columns: screens.length,
  screens,
  paneIds: screens.map((_, index) => `${id}-pane-${index}`),
})
const screens = (value: WorkspaceLayoutValue) =>
  parseWorkspaceTabs(value).map((entry) => entry.screens)
const ids = (value: WorkspaceLayoutValue) =>
  parseWorkspaceTabs(value).flatMap((entry) => [entry.id, ...tabPaneIds(entry)])
const withTab =
  (id: string, list: string[]) => (value: WorkspaceLayoutValue) => ({
    ...value,
    tabs: [...parseWorkspaceTabs(value), tab(id, list)],
    activeTabId: id,
  })
/** What `ade::workspace::open` leaves in the stored layout. */
const agentOpens = (id: string, list: string[], at: number) => {
  stored = {
    ...withTab(id, list)(stored ?? {}),
    activatedAt: at,
    activatedBy: 'function',
    revision: Number(stored?.revision ?? 0) + 1,
  }
}

beforeEach(() => {
  vi.stubGlobal('localStorage', memoryStorage())
  stored = {
    tabs: [tab('home', ['chat', 'traces'])],
    activeTabId: 'home',
    revision: 4,
  }
  reads = 0
  writes = 0
})
afterEach(() => vi.unstubAllGlobals())

describe('a window has its own layout', () => {
  it('changes in one never reach another, which asks nothing', async () => {
    const a = new Window('a')
    await a.show()
    await a.change()
    const b = new Window('b')
    const before = await b.show()
    await a.change(withTab('second', ['workers']))
    reads = 0
    expect(await b.show()).toEqual(before)
    expect(reads).toBe(0)
    expect(screens(await a.show())).toEqual([['chat', 'traces'], ['workers']])
  })

  it('is there after a reload without asking the ADE worker, ids included', async () => {
    const a = new Window('a')
    await a.show()
    await a.change(withTab('second', ['workers']))
    const before = ids(await a.show())
    a.close()
    reads = 0
    const again = new Window('a2', a.session)
    expect(ids(again.layout.initial() ?? {})).toEqual(before)
    expect(reads).toBe(0)
  })

  it('starts as a copy with its own ids while the window it copies is open', async () => {
    const a = new Window('a')
    await a.show()
    await a.change(withTab('second', ['chat', 'ext:ide']))
    savePaneChat('second:second-pane-0', 'chat-7')
    const b = new Window('b')
    const copy = b.layout.initial() ?? {}
    expect(screens(copy)).toEqual([
      ['chat', 'traces'],
      ['chat', 'ext:ide'],
    ])
    const own = ids(await a.show())
    expect(ids(copy).filter((id) => own.includes(id))).toEqual([])
    // The same tab is in front, and its chat column shows the same chat.
    const second = parseWorkspaceTabs(copy)[1]
    expect(copy.activeTabId).toBe(second.id)
    b.enter()
    expect(loadPaneChat(`${second.id}:${tabPaneIds(second)[0]}`)).toBe('chat-7')
  })

  it('keeps the ids of a window that is gone, for one new window only', async () => {
    const a = new Window('a')
    await a.show()
    await a.change()
    const before = ids(await a.show())
    a.close()
    const b = new Window('b')
    expect(ids(b.layout.initial() ?? {})).toEqual(before)
    const c = new Window('c')
    expect(ids(c.layout.initial() ?? {})).not.toEqual(before)
    // Closed, copied by b, and opened again: b has the ids now.
    const reopened = new Window('a2', a.session)
    expect(ids(reopened.layout.initial() ?? {})).not.toEqual(before)
  })

  it('gives a duplicated tab its own ids and the same tab in front', async () => {
    const a = new Window('a')
    await a.show()
    await a.change(withTab('second', ['workers']))
    a.session.setItem(
      'iii-workspace-active',
      JSON.stringify({ tabId: 'second', at: 1 }),
    )
    const twin = new Window('b', a.session.copy())
    const copy = twin.layout.initial() ?? {}
    expect(ids(copy)).not.toContain('second')
    expect(
      JSON.parse(twin.session.getItem('iii-workspace-active') ?? '').tabId,
    ).toBe(parseWorkspaceTabs(copy)[1].id)
  })

  it('starts from the stored layout on a new device', async () => {
    const a = new Window('a')
    expect(a.layout.initial()).toBeUndefined()
    expect(screens(await a.show())).toEqual([['chat', 'traces']])
  })
})

describe('what a function opens', () => {
  it('lands in the window used last and in no other', async () => {
    const a = new Window('a')
    await a.show()
    await a.change()
    const b = new Window('b')
    await b.show()
    await b.change()
    await a.show()
    agentOpens('agent', ['chat', 'ext:browser'], 900)
    expect(screens(await a.show())).toEqual([['chat', 'traces']])
    expect(screens(await b.show())).toEqual([
      ['chat', 'traces'],
      ['chat', 'ext:browser'],
    ])
  })

  it('waits for the next window used when nobody was there', async () => {
    const a = new Window('a')
    await a.show()
    await a.change()
    const b = new Window('b')
    await b.show()
    a.close()
    agentOpens('agent', ['chat', 'ext:browser'], 900)
    await b.change()
    const shown = await b.show()
    expect(screens(shown)).toEqual([
      ['chat', 'traces'],
      ['chat', 'ext:browser'],
    ])
    expect(shown).toMatchObject({
      activeTabId: 'agent',
      activatedAt: 900,
      activatedBy: 'function',
    })
  })

  it('stays when the person changes the layout at the same moment', async () => {
    const a = new Window('a')
    await a.show()
    await a.change()
    agentOpens('agent', ['ext:browser'], 900)
    await a.change(withTab('mine', ['workers']))
    expect(screens(await a.show())).toEqual([
      ['chat', 'traces'],
      ['ext:browser'],
      ['workers'],
    ])
  })
})

describe('without the ADE worker', () => {
  it('keeps a change whose write failed, and stores it with the next one', async () => {
    const a = new Window('a')
    await a.show()
    await a.change()
    const good = stored
    const base = (await a.layout.readForWrite()) ?? {}
    const next = withTab('offline', ['workers'])(base)
    a.layout.keep(next)
    stored = { ...good, revision: 99 }
    await expect(a.layout.write(next, base)).rejects.toThrow('moved')
    expect(screens(await a.show())).toEqual([['chat', 'traces'], ['workers']])
    await a.change()
    expect(screens(stored)).toEqual([['chat', 'traces'], ['workers']])
  })

  it('works on alone when an older one keeps no layout', async () => {
    const a = new Window('a')
    await a.show()
    stored = null
    await a.change(withTab('second', ['workers']))
    expect(writes).toBe(0)
    expect(a.layout.canBeNamed()).toBe(false)
    expect(screens(await a.show())).toEqual([['chat', 'traces'], ['workers']])
  })
})
