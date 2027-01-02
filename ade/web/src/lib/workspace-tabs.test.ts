import { describe, expect, it } from 'vitest'
import fixtures from './workspace-open.fixtures.json'
import {
  adjacentTabId,
  CHAT_SCREEN,
  chatSessionScreen,
  deepLinkScreen,
  defaultTabs,
  isChatScreen,
  liveChatDrafts,
  MAX_COLUMNS,
  type OpenDirection,
  parseActivation,
  parseActiveTabId,
  parseChatDrafts,
  parseWorkspaceTabs,
  resolveActiveTab,
  resolvePointer,
  screenForView,
  screenLabel,
  sessionIdForChatScreen,
  shouldFlushPendingWrite,
  type TabScreen,
  tabColumns,
  tabLabel,
  tabPaneIds,
  tabSizes,
  type WorkspaceTab,
  withActiveTabId,
  withAdjacentChatSwapped,
  withChatDrafts,
  withColumnAdded,
  withColumnRemoved,
  withOnlyPane,
  withPaneMoved,
  withPaneRemoved,
  withPaneSplit,
  withScreenDetached,
  withScreenOpenedBeside,
  withScreenSwapped,
  withTabClosed,
  withTabSizes,
  withWorkspaceScreenOpened,
  withWorkspaceTabs,
  workspaceLayoutSource,
} from './workspace-tabs'

const NO_EXT = new Map<string, string>()

describe('parseWorkspaceTabs', () => {
  it('migrates stored legacy screens to the Control plane worker page', () => {
    const tabs = [
      { id: 'built-in', screens: ['tower'] },
      { id: 'injected', screens: ['ext:tower'] },
    ]
    expect(parseWorkspaceTabs({ tabs })).toMatchObject([
      { id: 'built-in', screens: ['ext:control-plane'] },
      { id: 'injected', screens: ['ext:control-plane'] },
    ])
    expect(deepLinkScreen('#/tower')).toBeNull()
    expect(
      screenLabel(
        'ext:control-plane',
        new Map([['control-plane', 'Control plane']]),
      ),
    ).toBe('Control plane')
  })
  it('returns [] for an empty / malformed document', () => {
    expect(parseWorkspaceTabs({})).toEqual([])
    expect(parseWorkspaceTabs({ tabs: 'nope' })).toEqual([])
    expect(parseWorkspaceTabs({ tabs: null })).toEqual([])
    // The pre-data_dir shape (nested under the configuration entry's
    // `workspace` key) is migrated server-side; the document is flat.
    expect(
      parseWorkspaceTabs({
        workspace: { tabs: [{ id: 't', screens: ['chat'] }] },
      }),
    ).toEqual([])
  })

  it('keeps valid tabs (incl. empty and null columns) and drops malformed ones', () => {
    const tabs = parseWorkspaceTabs({
      tabs: [
        { id: 't1', screens: ['traces'] },
        { id: 't2', screens: ['chat', 'workers'] },
        { id: 't3', screens: ['ext:my-page'] },
        { id: 't4', columns: 2, screens: [] },
        { id: 't5', columns: 2, screens: [null, 'traces'] },
        { id: 't6', columns: 3, screens: ['traces', 'chat', 'workers'] },
        { id: 't7', columns: 2, screens: ['chat', 'traces'], sizes: [1, 3] },
        { id: 't8', screens: ['chat:child:attempt:2'] },
        { id: 'bad-empty-chat-session', screens: ['chat:'] },
        { id: 'bad-screen', screens: ['nonsense'] },
        {
          id: 'bad-too-many-screens',
          screens: Array.from({ length: MAX_COLUMNS + 1 }, () => 'traces'),
        },
        {
          id: 'bad-columns',
          columns: MAX_COLUMNS + 1,
          screens: ['traces'],
        },
        { id: 'bad-sizes', screens: ['traces'], sizes: [0, -1] },
        { screens: ['traces'] },
      ],
    })
    expect(tabs.map((t) => t.id)).toEqual([
      't1',
      't2',
      't3',
      't4',
      't5',
      't6',
      't7',
      't8',
    ])
  })

  it("migrates legacy 'configuration' screens to empty columns", () => {
    const tabs = parseWorkspaceTabs({
      tabs: [{ id: 'cfg', columns: 2, screens: ['configuration', 'traces'] }],
    })
    expect(tabs).toHaveLength(1)
    expect(tabs[0].screens).toEqual([null, 'traces'])
  })

  it('rewrites migrated per-worker screens to their ext form', () => {
    const tabs = parseWorkspaceTabs({
      tabs: [
        { id: 'mig', columns: 2, screens: ['memory', 'worktrees'] },
        { id: 'mig2', columns: 2, screens: ['browser', 'github'] },
      ],
    })
    expect(tabs).toHaveLength(2)
    expect(tabs[0].screens).toEqual(['ext:memory', 'ext:worktree'])
    expect(tabs[1].screens).toEqual(['ext:browser', 'ext:github'])
  })

  it('reads a stored Triggers screen as the Observers page', () => {
    const tabs = parseWorkspaceTabs({
      tabs: [{ id: 'obs', columns: 2, screens: ['chat', 'ext:triggers'] }],
    })
    expect(tabs[0].screens).toEqual(['chat', 'ext:observers'])
  })

  it('round-trips valid pane ids and strips only malformed identity metadata', () => {
    const tabs = parseWorkspaceTabs({
      tabs: [
        {
          id: 'stable',
          columns: 2,
          screens: ['chat', 'traces'],
          paneIds: ['pane-chat', 'pane-traces'],
        },
        {
          id: 'legacy',
          columns: 2,
          screens: ['chat', 'traces'],
          paneIds: ['pane-chat', ''],
        },
        {
          id: 'wrong-shape',
          columns: 1,
          screens: ['chat'],
          paneIds: 'legacy-value',
        },
        {
          id: 'duplicate',
          columns: 2,
          screens: ['chat', 'traces'],
          paneIds: ['same', 'same'],
        },
        {
          id: 'misaligned',
          columns: 2,
          screens: ['chat', 'traces'],
          paneIds: ['only-one'],
        },
      ],
    })

    expect(tabs).toHaveLength(5)
    expect(tabs[0].paneIds).toEqual(['pane-chat', 'pane-traces'])
    for (const tab of tabs.slice(1)) expect(tab).not.toHaveProperty('paneIds')
  })
})

describe('a fresh workspace', () => {
  // `default_tabs` in `ade/src/functions/workspace.rs` answers the same.
  it('is one tab with the chat alone', () => {
    expect(defaultTabs()).toEqual([
      { id: 'tab-home', columns: 1, screens: ['chat'] },
    ])
  })
})

describe('tabColumns', () => {
  it('prefers the explicit count, falls back to the screen count', () => {
    expect(tabColumns({ id: 't', columns: 2, screens: [] })).toBe(2)
    expect(
      tabColumns({ id: 't', columns: 1, screens: ['chat', 'traces'] }),
    ).toBe(1)
    expect(tabColumns({ id: 't', screens: ['chat', 'traces'] })).toBe(2)
    expect(tabColumns({ id: 't', screens: [] })).toBe(1)
  })
})

describe('active pointer round-trip', () => {
  it('writes and reads the pointer without clobbering siblings', () => {
    const value = withActiveTabId(
      { fromTheFuture: { keep: true }, tabs: defaultTabs() },
      'tab-x',
    )
    expect(parseActiveTabId(value)).toBe('tab-x')
    expect(value.fromTheFuture).toEqual({ keep: true })
    expect(parseWorkspaceTabs(value)).toEqual(defaultTabs())
  })

  it('withWorkspaceTabs preserves the active pointer', () => {
    const value = withWorkspaceTabs(withActiveTabId({}, 'tab-y'), defaultTabs())
    expect(parseActiveTabId(value)).toBe('tab-y')
  })
})

describe('screen mapping + labels', () => {
  it('round-trips session-specific chat screens without splitting session ids', () => {
    expect(isChatScreen(CHAT_SCREEN)).toBe(true)
    expect(isChatScreen('chat:child:attempt:2')).toBe(true)
    expect(isChatScreen('chat:')).toBe(false)
    expect(isChatScreen('traces')).toBe(false)
    expect(chatSessionScreen('child:attempt:2')).toBe('chat:child:attempt:2')
    expect(chatSessionScreen('  child  ')).toBe('chat:child')
    expect(sessionIdForChatScreen('chat:child:attempt:2')).toBe(
      'child:attempt:2',
    )
    expect(sessionIdForChatScreen(CHAT_SCREEN)).toBeNull()
    expect(sessionIdForChatScreen('chat:')).toBeNull()
    expect(() => chatSessionScreen('')).toThrow(/non-empty session id/)
    expect(() => chatSessionScreen('   ')).toThrow(/non-empty session id/)
  })

  it('maps views to screens; configuration has none', () => {
    expect(screenForView('workers')).toBe('workers')
    expect(screenForView('traces')).toBe('traces')
    // Settings are an overlay page, not a tab screen.
    expect(screenForView('configuration')).toBeNull()
  })

  it('resolves deep links to screens and ignores everything else', () => {
    expect(deepLinkScreen('#/workers')).toBe('workers')
    // `#/traces` is a standalone surface, never a workspace deep link.
    expect(deepLinkScreen('#/traces')).toBeNull()
    // The bare hash is what a consumed deep link leaves behind: not a link.
    expect(deepLinkScreen('')).toBeNull()
    expect(deepLinkScreen('#/')).toBeNull()
    expect(deepLinkScreen('#/configuration/workers/browser')).toBeNull()
    expect(deepLinkScreen('#/worker/state')).toBeNull()
    expect(deepLinkScreen('#/ext/state-manager')).toBeNull()
  })

  it('labels ext screens through the registry, falling back to the id', () => {
    const titles = new Map([['my-page', 'my page']])
    expect(screenLabel('ext:my-page', titles)).toBe('my page')
    expect(screenLabel('ext:ghost', titles)).toBe('ghost')
    expect(screenLabel('chat:child', titles)).toBe('chat')
    expect(screenLabel('traces', titles)).toBe('traces')
  })

  it('tab labels join attached screens; empty tabs read "new tab"', () => {
    expect(tabLabel({ id: 't', screens: ['chat', 'traces'] }, NO_EXT)).toBe(
      'chat + traces',
    )
    expect(
      tabLabel({ id: 't', columns: 2, screens: [null, 'traces'] }, NO_EXT),
    ).toBe('traces')
    expect(tabLabel({ id: 't', columns: 2, screens: [] }, NO_EXT)).toBe(
      'new tab',
    )
    expect(
      tabLabel({ id: 't', name: 'my board', screens: ['traces'] }, NO_EXT),
    ).toBe('my board')
  })
})

describe('resolveActiveTab', () => {
  const chatTraces: WorkspaceTab = { id: 'home', screens: ['chat', 'traces'] }
  const solo: WorkspaceTab = { id: 'solo', screens: ['workers'] }
  const named: WorkspaceTab = {
    id: 'named',
    name: 'board',
    screens: ['chat', 'traces'],
  }

  it('follows a pointer at an existing tab', () => {
    expect(resolveActiveTab([solo, chatTraces], 'solo')).toBe(solo)
  })

  it('lands on the chat+traces tab when the pointer is missing or stale', () => {
    expect(resolveActiveTab([solo, chatTraces], undefined)).toBe(chatTraces)
    expect(resolveActiveTab([solo, chatTraces], 'closed')).toBe(chatTraces)
    expect(resolveActiveTab([solo, named], undefined)).toBe(named)
  })

  it('lands on the chat alone too, which a fresh workspace has', () => {
    const [home] = defaultTabs()
    expect(resolveActiveTab([solo, home], undefined)).toBe(home)
    expect(resolveActiveTab([solo, home], 'closed')).toBe(home)
  })

  it('falls back to the first tab when no default tab exists', () => {
    const board: WorkspaceTab = { id: 'b', screens: ['chat', 'workers'] }
    expect(resolveActiveTab([solo], undefined)).toBe(solo)
    expect(resolveActiveTab([solo, board], undefined)).toBe(solo)
  })
})

describe('tabSizes', () => {
  it('normalizes stored fractions and falls back to equal widths', () => {
    const tab: WorkspaceTab = {
      id: 't',
      columns: 2,
      screens: ['chat', 'traces'],
      sizes: [1, 3],
    }
    expect(tabSizes(tab)).toEqual([0.25, 0.75])
    // Mismatched length / junk → equal split.
    expect(tabSizes({ ...tab, sizes: [1] })).toEqual([0.5, 0.5])
    expect(tabSizes({ ...tab, sizes: undefined })).toEqual([0.5, 0.5])
  })
})

describe('tabPaneIds', () => {
  it('uses stored identities and supplies deterministic ids for legacy tabs', () => {
    expect(
      tabPaneIds({
        id: 'stable',
        columns: 2,
        screens: ['chat', 'traces'],
        paneIds: ['pane-chat', 'pane-traces'],
      }),
    ).toEqual(['pane-chat', 'pane-traces'])
    expect(
      tabPaneIds({
        id: 'legacy',
        columns: 2,
        screens: ['chat', 'traces'],
      }),
    ).toEqual(['legacy:pane:0', 'legacy:pane:1'])
  })

  it('falls back when stored identities are duplicated or misaligned', () => {
    expect(
      tabPaneIds({
        id: 'legacy',
        columns: 2,
        screens: ['chat', 'traces'],
        paneIds: ['duplicate', 'duplicate'],
      }),
    ).toEqual(['legacy:pane:0', 'legacy:pane:1'])
  })
})

describe('panel column transforms', () => {
  const base: WorkspaceTab = { id: 't', columns: 1, screens: ['traces'] }

  it('adds an empty column on the chosen side at 1/(n+1) width', () => {
    const right = withColumnAdded(base, 'right')
    expect(right.columns).toBe(2)
    expect(right.screens).toEqual(['traces', null])
    expect(right.sizes).toEqual([0.5, 0.5])

    const left = withColumnAdded(base, 'left')
    expect(left.screens).toEqual([null, 'traces'])
  })

  it('preserves pane identities across insertion and removal', () => {
    const stable: WorkspaceTab = {
      id: 'stable',
      columns: 2,
      screens: ['chat', null],
      paneIds: ['pane-chat', 'pane-empty'],
    }
    const inserted = withColumnAdded(stable, 'left')
    expect(inserted.paneIds?.slice(1)).toEqual(['pane-chat', 'pane-empty'])
    expect(new Set(inserted.paneIds).size).toBe(3)

    const removed = withColumnRemoved(inserted, 1)
    expect(removed.paneIds).toEqual([inserted.paneIds?.[0], 'pane-empty'])

    const removedAfterMove = withPaneRemoved(inserted, 'pane-empty')
    expect(removedAfterMove.paneIds).not.toContain('pane-empty')
    expect(withPaneRemoved(inserted, 'missing-pane')).toBe(inserted)
  })

  it('captures deterministic legacy identities on the first structural edit', () => {
    const legacy: WorkspaceTab = {
      id: 'legacy',
      columns: 2,
      screens: ['chat', 'traces'],
    }
    const inserted = withColumnAdded(legacy, 'left')

    expect(inserted.paneIds?.slice(1)).toEqual([
      'legacy:pane:0',
      'legacy:pane:1',
    ])
  })

  it('keeps existing ratios inside the remaining space', () => {
    const twoCol: WorkspaceTab = {
      id: 't',
      columns: 2,
      screens: ['chat', 'traces'],
      sizes: [0.75, 0.25],
    }
    const three = withColumnAdded(twoCol, 'right')
    expect(three.sizes?.map((s) => Math.round(s * 100))).toEqual([50, 17, 33])
  })

  it('grows beyond three panels, caps at the safety ceiling, and never removes the last column', () => {
    let many = base
    for (let index = 1; index < MAX_COLUMNS; index += 1) {
      many = withColumnAdded(many, 'right')
    }
    expect(tabColumns(many)).toBe(MAX_COLUMNS)
    expect(many.screens).toHaveLength(MAX_COLUMNS)
    expect(withColumnAdded(many, 'right')).toBe(many)
    expect(withColumnRemoved(base, 0)).toBe(base)
  })

  it('removing a column re-normalizes the rest', () => {
    const three = withColumnAdded(withColumnAdded(base, 'right'), 'right')
    const two = withColumnRemoved(three, 2)
    expect(two.columns).toBe(2)
    expect(two.screens).toEqual(['traces', null])
    const total = (two.sizes ?? []).reduce((a, b) => a + b, 0)
    expect(total).toBeCloseTo(1)
  })

  it('moves the screen, pane identity, and width together', () => {
    const tab: WorkspaceTab = {
      id: 'movable',
      columns: 3,
      screens: ['chat', 'traces', null],
      paneIds: ['pane-chat', 'pane-traces', 'pane-empty'],
      sizes: [0.2, 0.3, 0.5],
    }

    const moved = withPaneMoved(tab, 'pane-chat', 'pane-empty')
    expect(moved.screens).toEqual(['traces', null, 'chat'])
    expect(moved.paneIds).toEqual(['pane-traces', 'pane-empty', 'pane-chat'])
    expect(moved.sizes).toEqual([0.3, 0.5, 0.2])
    expect(withPaneMoved(tab, 'missing', 'pane-empty')).toBe(tab)
  })

  it('round-trips through the validator with more than three columns', () => {
    const four = withColumnAdded(
      withColumnAdded(withColumnAdded(base, 'right'), 'left'),
      'right',
    )
    const parsed = parseWorkspaceTabs({ tabs: [four] })
    expect(parsed).toHaveLength(1)
    expect(tabColumns(parsed[0])).toBe(4)
  })
})

describe('withScreenSwapped', () => {
  const tab: WorkspaceTab = {
    id: 'a',
    columns: 3,
    screens: [CHAT_SCREEN, 'ext:kanban-board', 'chat:s-1'],
    paneIds: ['pane-chat', 'pane-kanban', 'pane-s1'],
  }

  it('puts the new screen in the column of the one it replaces, with a fresh pane', () => {
    const next = withScreenSwapped(tab, 'chat:s-1', 'chat:s-2', () => 'pane-s2')
    expect(next?.screens).toEqual([CHAT_SCREEN, 'ext:kanban-board', 'chat:s-2'])
    expect(next?.paneIds).toEqual(['pane-chat', 'pane-kanban', 'pane-s2'])
    expect(next?.columns).toBe(3)
  })

  it('declines when the replaced screen is gone or the new one is already shown', () => {
    expect(withScreenSwapped(tab, 'chat:closed', 'chat:s-2')).toBeNull()
    expect(withScreenSwapped(tab, 'chat:s-1', CHAT_SCREEN)).toBeNull()
  })
})

describe('withScreenOpenedBeside', () => {
  it('uses the empty column beside chat before growing the split', () => {
    const tab: WorkspaceTab = {
      id: 'a',
      columns: 2,
      screens: [CHAT_SCREEN, null],
    }
    expect(withScreenOpenedBeside(tab, 'ext:ide')?.screens).toEqual([
      CHAT_SCREEN,
      'ext:ide',
    ])
  })

  it('inserts beside chat without replacing another panel', () => {
    const tab: WorkspaceTab = {
      id: 'a',
      columns: 2,
      screens: [CHAT_SCREEN, 'traces'],
      paneIds: ['pane-chat', 'pane-traces'],
    }
    const next = withScreenOpenedBeside(tab, 'ext:ide')
    expect(next?.screens).toEqual([CHAT_SCREEN, 'ext:ide', 'traces'])
    expect(next?.paneIds?.[0]).toBe('pane-chat')
    expect(next?.paneIds?.[2]).toBe('pane-traces')
    expect(next?.sizes?.reduce((sum, value) => sum + value, 0)).toBeCloseTo(1)
  })

  it('treats a session-specific chat as the chat placement anchor', () => {
    const tab: WorkspaceTab = {
      id: 'a',
      columns: 2,
      screens: ['chat:parent:attempt:1', 'traces'],
    }
    expect(withScreenOpenedBeside(tab, 'chat:child')?.screens).toEqual([
      'chat:parent:attempt:1',
      'chat:child',
      'traces',
    ])
  })

  it('reuses an existing screen and refuses to overwrite a full tab', () => {
    const existing: WorkspaceTab = {
      id: 'a',
      columns: 2,
      screens: [CHAT_SCREEN, 'ext:ide'],
    }
    expect(withScreenOpenedBeside(existing, 'ext:ide')).toBe(existing)

    const fullScreens = [
      CHAT_SCREEN,
      ...Array.from(
        { length: MAX_COLUMNS - 1 },
        (_, index) => `ext:full-${index}`,
      ),
    ]
    const full: WorkspaceTab = {
      id: 'b',
      columns: MAX_COLUMNS,
      screens: fullScreens,
    }
    expect(withScreenOpenedBeside(full, 'ext:ide')).toBeNull()
  })
})

describe('withWorkspaceScreenOpened', () => {
  it('activates an already-open panel without duplicating it', () => {
    const tabs: WorkspaceTab[] = [
      { id: 'chat', screens: [CHAT_SCREEN, 'traces'] },
      { id: 'shell', screens: ['ext:ide'] },
    ]
    expect(
      withWorkspaceScreenOpened(tabs, 'chat', 'ext:ide', () => 'new'),
    ).toEqual({
      tabs,
      activeTabId: 'shell',
    })
  })

  it('stays put when the workspace you are on already shows that screen', () => {
    const tabs: WorkspaceTab[] = [
      { id: 'first-chat', screens: [CHAT_SCREEN] },
      { id: 'chat-and-shell', screens: [CHAT_SCREEN, 'ext:ide'] },
    ]
    // Opening chat from the second tab must not send you to the first one
    // just because it was created earlier.
    expect(
      withWorkspaceScreenOpened(
        tabs,
        'chat-and-shell',
        CHAT_SCREEN,
        () => 'new',
      ),
    ).toEqual({ tabs, activeTabId: 'chat-and-shell' })
  })

  it('opens chat beside the asking screen instead of jumping to another tab', () => {
    const tabs: WorkspaceTab[] = [
      { id: 'chat', screens: [CHAT_SCREEN, 'traces'] },
      { id: 'ide', screens: ['ext:ide'] },
    ]
    const opened = withWorkspaceScreenOpened(
      tabs,
      'ide',
      CHAT_SCREEN,
      () => 'new',
      () => 'pane-new',
      'ext:ide',
      'right',
    )
    expect(opened.activeTabId).toBe('ide')
    expect(opened.tabs[1].screens).toEqual(['ext:ide', CHAT_SCREEN])
    // Without an anchor in this tab, the open chat elsewhere still wins.
    expect(
      withWorkspaceScreenOpened(tabs, 'ide', CHAT_SCREEN, () => 'new')
        .activeTabId,
    ).toBe('chat')
  })

  it('reuses the exact chat session but keeps distinct sessions distinct', () => {
    const tabs: WorkspaceTab[] = [
      {
        id: 'session',
        columns: 2,
        screens: ['chat:child:attempt:1', 'traces'],
      },
    ]
    expect(
      withWorkspaceScreenOpened(
        tabs,
        'session',
        'chat:child:attempt:1',
        () => 'new',
      ),
    ).toEqual({ tabs, activeTabId: 'session' })

    const distinct = withWorkspaceScreenOpened(
      tabs,
      'session',
      'chat:child:attempt:2',
      () => 'new',
      () => 'pane-new',
    )
    expect(distinct.tabs[0].screens).toEqual([
      'chat:child:attempt:1',
      'chat:child:attempt:2',
      'traces',
    ])
  })

  it('places beside chat, then creates a safe split when the active tab is full', () => {
    const open = withWorkspaceScreenOpened(
      [{ id: 'chat', columns: 2, screens: [CHAT_SCREEN, 'traces'] }],
      'chat',
      'ext:ide',
      () => 'new',
    )
    expect(open.tabs[0].screens).toEqual([CHAT_SCREEN, 'ext:ide', 'traces'])

    const fullScreens = [
      CHAT_SCREEN,
      ...Array.from(
        { length: MAX_COLUMNS - 1 },
        (_, index) => `ext:full-${index}`,
      ),
    ]
    const full = withWorkspaceScreenOpened(
      [
        {
          id: 'full',
          columns: MAX_COLUMNS,
          screens: fullScreens,
        },
      ],
      'full',
      'ext:ide',
      () => 'new',
    )
    expect(full.activeTabId).toBe('new')
    expect(full.tabs[1]).toEqual({
      id: 'new',
      columns: 2,
      screens: [CHAT_SCREEN, 'ext:ide'],
    })
  })

  it('opens a session-specific chat alone when a new tab is required', () => {
    const fullScreens = Array.from(
      { length: MAX_COLUMNS },
      (_, index) => `ext:full-${index}`,
    )
    const opened = withWorkspaceScreenOpened(
      [{ id: 'full', columns: MAX_COLUMNS, screens: fullScreens }],
      'full',
      'chat:child',
      () => 'new',
    )
    expect(opened.tabs[1]).toEqual({
      id: 'new',
      columns: 1,
      screens: ['chat:child'],
    })
  })
})

describe('withScreenDetached', () => {
  const base: WorkspaceTab = { id: 't', columns: 1, screens: ['traces'] }

  it('blanks the column but keeps it (and the column count)', () => {
    const detached = withScreenDetached(base, 0)
    expect(detached.columns).toBe(1)
    expect(detached.screens).toEqual([null])
  })

  it('only touches the addressed column', () => {
    const two: WorkspaceTab = {
      id: 't',
      columns: 2,
      screens: ['chat', 'traces'],
    }
    expect(withScreenDetached(two, 1).screens).toEqual(['chat', null])
  })

  it('is a no-op for empty columns and out-of-range indexes', () => {
    const empty: WorkspaceTab = { id: 't', columns: 1, screens: [null] }
    expect(withScreenDetached(empty, 0)).toBe(empty)
    expect(withScreenDetached(base, 1)).toBe(base)
    expect(withScreenDetached(base, -1)).toBe(base)
  })

  it('round-trips through the validator', () => {
    const detached = withScreenDetached(base, 0)
    const parsed = parseWorkspaceTabs({ tabs: [detached] })
    expect(parsed).toHaveLength(1)
    expect(parsed[0].screens).toEqual([null])
  })
})

describe('ade::workspace fixtures (shared with the Rust worker)', () => {
  for (const f of fixtures.open) {
    it(`open: ${f.name}`, () => {
      const result = withWorkspaceScreenOpened(
        f.tabs as WorkspaceTab[],
        f.activeTabId,
        f.screen,
        () => 'tab-new',
        () => 'pane-new',
        ('relativeTo' in f ? f.relativeTo : CHAT_SCREEN) as TabScreen,
        ('direction' in f ? f.direction : 'right') as OpenDirection,
      )
      expect({ tabs: result.tabs, activeTabId: result.activeTabId }).toEqual(
        f.expect,
      )
    })
  }

  for (const f of fixtures.close) {
    it(`close: ${f.name}`, () => {
      const tabIds: string[] = []
      const tabs = (f.tabs as WorkspaceTab[]).map((tab) => {
        const column = tab.screens.indexOf(f.screen)
        if (column < 0) return tab
        tabIds.push(tab.id)
        return tabColumns(tab) > 1
          ? withColumnRemoved(tab, column)
          : withScreenDetached(tab, column)
      })
      expect({ tabIds, tabs }).toEqual(f.expect)
    })
  }
})

describe('workspaceLayoutSource', () => {
  it('is pending until the first answer, then server or local', () => {
    expect(workspaceLayoutSource(false, false)).toBe('pending')
    expect(workspaceLayoutSource(true, false)).toBe('local')
    expect(workspaceLayoutSource(true, true)).toBe('server')
  })

  it('flips from local to server when a later poll succeeds', () => {
    const timeline = [
      [true, false],
      [true, false],
      [true, true],
    ] as const
    expect(timeline.map(([f, a]) => workspaceLayoutSource(f, a))).toEqual([
      'local',
      'local',
      'server',
    ])
  })
})

describe('shouldFlushPendingWrite', () => {
  it('flushes only once hydrated and something is queued', () => {
    expect(shouldFlushPendingWrite('pending', true)).toBe(false)
    expect(shouldFlushPendingWrite('pending', false)).toBe(false)
    expect(shouldFlushPendingWrite('server', false)).toBe(false)
    expect(shouldFlushPendingWrite('server', true)).toBe(true)
    expect(shouldFlushPendingWrite('local', true)).toBe(true)
  })
})

describe('withTabClosed', () => {
  const tabs: WorkspaceTab[] = [
    { id: 'a', screens: ['chat'] },
    { id: 'b', screens: ['traces'] },
    { id: 'c', screens: ['workers'] },
  ]

  it('closing the active tab lands on its right-hand neighbour', () => {
    const next = withTabClosed({ tabs, activeTabId: 'b' }, 'b')
    expect(next.tabs.map((t) => t.id)).toEqual(['a', 'c'])
    expect(next.activeTabId).toBe('c')
  })

  it('closing the active last tab lands on the one before it', () => {
    const next = withTabClosed({ tabs, activeTabId: 'c' }, 'c')
    expect(next.tabs.map((t) => t.id)).toEqual(['a', 'b'])
    expect(next.activeTabId).toBe('b')
  })

  it('closing another tab keeps the selection', () => {
    const next = withTabClosed({ tabs, activeTabId: 'a' }, 'c')
    expect(next.tabs.map((t) => t.id)).toEqual(['a', 'b'])
    expect(next.activeTabId).toBe('a')
  })

  it('never closes the final tab and ignores unknown ids', () => {
    const solo = { tabs: [tabs[0]], activeTabId: 'a' }
    expect(withTabClosed(solo, 'a')).toBe(solo)
    const state = { tabs, activeTabId: 'a' }
    expect(withTabClosed(state, 'zzz')).toBe(state)
  })
})

describe('adjacentTabId', () => {
  const tabs: WorkspaceTab[] = [
    { id: 'a', screens: [] },
    { id: 'b', screens: [] },
    { id: 'c', screens: [] },
  ]

  it('steps forward and back with wrap-around', () => {
    expect(adjacentTabId(tabs, 'a', 1)).toBe('b')
    expect(adjacentTabId(tabs, 'c', 1)).toBe('a')
    expect(adjacentTabId(tabs, 'a', -1)).toBe('c')
  })

  it('has nowhere to go with one tab', () => {
    expect(adjacentTabId([tabs[0]], 'a', 1)).toBeUndefined()
  })
})

describe('activation provenance', () => {
  it('stamps who moved the pointer and when', () => {
    const value = withActiveTabId({}, 'tab-x', 'browser', 1234)
    expect(parseActivation(value)).toEqual({
      tabId: 'tab-x',
      at: 1234,
      by: 'browser',
    })
  })

  it('reads a pointer written before the fields existed', () => {
    expect(parseActivation({ activeTabId: 'old' })).toEqual({
      tabId: 'old',
      at: 0,
      by: 'browser',
    })
    expect(parseActivation({})).toBeUndefined()
  })

  it('treats anything but "function" as a browser write', () => {
    expect(
      parseActivation({
        activeTabId: 't',
        activatedAt: 3,
        activatedBy: 'robot',
      }),
    ).toMatchObject({ by: 'browser' })
  })
})

describe('resolvePointer', () => {
  const browser = { tabId: 'server', at: 50, by: 'browser' as const }
  const fn = { tabId: 'server', at: 50, by: 'function' as const }

  it('a browser with no choice lands on the server pointer', () => {
    expect(resolvePointer(null, browser)).toBe('server')
    expect(resolvePointer(null, fn)).toBe('server')
    expect(resolvePointer(null, undefined)).toBeUndefined()
  })

  it("another browser's click never switches this one", () => {
    expect(resolvePointer({ tabId: 'mine', at: 10 }, browser)).toBe('mine')
    expect(resolvePointer({ tabId: 'mine', at: 90 }, browser)).toBe('mine')
  })

  it('an unfollowed function activation wins whatever the clocks say', () => {
    expect(resolvePointer({ tabId: 'mine', at: 10 }, fn)).toBe('server')
    expect(resolvePointer({ tabId: 'mine', at: 90 }, fn)).toBe('server')
  })

  it('a followed function activation yields to the later local choice', () => {
    expect(resolvePointer({ tabId: 'mine', at: 90, followed: 50 }, fn)).toBe(
      'mine',
    )
    expect(resolvePointer({ tabId: 'mine', at: 90, followed: 40 }, fn)).toBe(
      'server',
    )
  })
})

describe('persisted shapes from earlier releases', () => {
  it('restores a 1.9.x layout without activation fields or pane ids', () => {
    // The same object the worker lifts out of the configuration entry's
    // `workspace` key into `<data_dir>/workspace.json` on first boot.
    const value = {
      tabs: [
        { id: 'tab-home', columns: 2, screens: ['chat', 'traces'] },
        { id: 'tab-2', name: 'Shell', screens: ['ext:ide'] },
      ],
      activeTabId: 'tab-2',
    }
    const tabs = parseWorkspaceTabs(value)
    expect(tabs.map((t) => t.id)).toEqual(['tab-home', 'tab-2'])
    expect(tabPaneIds(tabs[1])).toEqual(['tab-2:pane:0'])
    expect(resolvePointer(null, parseActivation(value))).toBe('tab-2')
  })
})

describe('withTabSizes', () => {
  const tab: WorkspaceTab = {
    id: 'a',
    columns: 3,
    screens: ['chat', 'ext:learn-iii', 'traces'],
  }

  it('normalizes one positive width per column', () => {
    expect(withTabSizes(tab, [3, 4, 3]).sizes).toEqual([0.3, 0.4, 0.3])
  })

  it('leaves the tab alone for a wrong count or a non-positive width', () => {
    expect(withTabSizes(tab, [0.5, 0.5])).toBe(tab)
    expect(withTabSizes(tab, [0.5, 0, 0.5])).toBe(tab)
    expect(withTabSizes(tab, [0.5, Number.NaN, 0.5])).toBe(tab)
    expect(withTabSizes(tab, undefined)).toBe(tab)
  })
})

describe('withPaneSplit', () => {
  const tab: WorkspaceTab = {
    id: 't',
    columns: 2,
    screens: ['ext:ide', 'traces'],
    paneIds: ['ide', 'traces'],
    sizes: [0.6, 0.4],
  }

  it('puts the new column right beside the pane, at half its width', () => {
    const next = withPaneSplit(tab, 'ide', 'right', CHAT_SCREEN, () => 'new')
    expect(next.screens).toEqual(['ext:ide', CHAT_SCREEN, 'traces'])
    expect(next.paneIds).toEqual(['ide', 'new', 'traces'])
    // The other pane keeps its width.
    expect(next.sizes).toEqual([0.3, 0.3, 0.4])
  })

  it('splits to the left, empty when no screen is named', () => {
    const next = withPaneSplit(tab, 'traces', 'left', null, () => 'new')
    expect(next.screens).toEqual(['ext:ide', null, 'traces'])
    expect(next.paneIds).toEqual(['ide', 'new', 'traces'])
    expect(next.sizes).toEqual([0.6, 0.2, 0.2])
  })

  it('fills an empty neighbour on that side instead of adding a column', () => {
    const withEmpty: WorkspaceTab = {
      ...tab,
      columns: 3,
      screens: ['ext:ide', null, 'traces'],
      paneIds: ['ide', 'empty', 'traces'],
      sizes: [0.4, 0.2, 0.4],
    }
    const next = withPaneSplit(withEmpty, 'ide', 'right', CHAT_SCREEN)
    expect(next.screens).toEqual(['ext:ide', CHAT_SCREEN, 'traces'])
    expect(next.paneIds).toEqual(['ide', 'empty', 'traces'])
    expect(next.sizes).toEqual([0.4, 0.2, 0.4])
  })

  it('leaves the tab alone for a screen it shows, or a pane it lacks', () => {
    expect(withPaneSplit(tab, 'ide', 'right', 'traces')).toBe(tab)
    expect(withPaneSplit(tab, 'gone', 'right', CHAT_SCREEN)).toBe(tab)
  })

  it('stops at the column ceiling', () => {
    const full: WorkspaceTab = {
      id: 'full',
      columns: MAX_COLUMNS,
      screens: Array.from({ length: MAX_COLUMNS }, () => null),
    }
    expect(withPaneSplit(full, tabPaneIds(full)[0], 'right')).toBe(full)
  })
})

describe('withOnlyPane', () => {
  it('keeps one pane, at full width, under its own identity', () => {
    const tab: WorkspaceTab = {
      id: 't',
      columns: 3,
      screens: [CHAT_SCREEN, 'ext:ide', null],
      paneIds: ['chat', 'ide', 'empty'],
      sizes: [0.3, 0.5, 0.2],
    }
    expect(withOnlyPane(tab, 'ide')).toEqual({
      id: 't',
      columns: 1,
      screens: ['ext:ide'],
      paneIds: ['ide'],
      sizes: [1],
    })
  })

  it('is a no-op for a lone pane or an unknown one', () => {
    const lone: WorkspaceTab = { id: 't', columns: 1, screens: ['traces'] }
    expect(withOnlyPane(lone, tabPaneIds(lone)[0])).toBe(lone)
    expect(withOnlyPane(lone, 'gone')).toBe(lone)
  })
})

describe("the IDE's retired side-chat column", () => {
  it('reads back as the chat, keeping the tab', () => {
    const [tab] = parseWorkspaceTabs({
      tabs: [{ id: 'ide', columns: 2, screens: ['ext:ide', 'side-chat'] }],
    })
    expect(tab.screens).toEqual(['ext:ide', CHAT_SCREEN])
  })

  it('becomes an empty column when the tab already shows a chat', () => {
    const [tab] = parseWorkspaceTabs({
      tabs: [
        {
          id: 'ide',
          columns: 3,
          screens: [CHAT_SCREEN, 'ext:ide', 'side-chat'],
        },
      ],
    })
    expect(tab.screens).toEqual([CHAT_SCREEN, 'ext:ide', null])
  })
})

describe('the chat asked for beside the IDE', () => {
  it('joins the IDE in this tab, even when another tab shows a chat', () => {
    const tabs: WorkspaceTab[] = [
      { id: 'home', columns: 1, screens: [CHAT_SCREEN] },
      { id: 'code', columns: 1, screens: ['ext:ide'], paneIds: ['ide'] },
    ]
    const result = withWorkspaceScreenOpened(
      tabs,
      'code',
      CHAT_SCREEN,
      () => 'tab-new',
      () => 'pane-new',
      'ext:ide',
      'right',
    )
    expect(result.activeTabId).toBe('code')
    expect(result.tabs[1].screens).toEqual(['ext:ide', CHAT_SCREEN])
    expect(result.tabs[0]).toBe(tabs[0])
  })

  it('stays put when this tab already shows the chat', () => {
    const tabs: WorkspaceTab[] = [
      { id: 'code', columns: 2, screens: [CHAT_SCREEN, 'ext:ide'] },
    ]
    const result = withWorkspaceScreenOpened(
      tabs,
      'code',
      CHAT_SCREEN,
      undefined,
      undefined,
      'ext:ide',
    )
    expect(result.tabs).toBe(tabs)
  })
})

describe('withAdjacentChatSwapped', () => {
  const tab: WorkspaceTab = {
    id: 'a',
    columns: 3,
    screens: ['ext:kanban-board', 'chat:s-1', CHAT_SCREEN],
    paneIds: ['pane-kanban', 'pane-s1', 'pane-chat'],
  }

  it('takes the session chat beside the page, whoever opened it', () => {
    const next = withAdjacentChatSwapped(
      tab,
      'ext:kanban-board',
      'right',
      'chat:s-2',
      () => 'pane-s2',
    )
    expect(next?.screens).toEqual(['ext:kanban-board', 'chat:s-2', CHAT_SCREEN])
    expect(next?.paneIds).toEqual(['pane-kanban', 'pane-s2', 'pane-chat'])
  })

  it("never takes the workspace's own chat, another page, or a column on the far side", () => {
    const ownChat: WorkspaceTab = {
      ...tab,
      screens: ['ext:kanban-board', CHAT_SCREEN, 'chat:s-1'],
    }
    expect(
      withAdjacentChatSwapped(ownChat, 'ext:kanban-board', 'right', 'chat:s-2'),
    ).toBeNull()
    const page: WorkspaceTab = {
      ...tab,
      screens: ['ext:kanban-board', 'ext:state', 'chat:s-1'],
    }
    expect(
      withAdjacentChatSwapped(page, 'ext:kanban-board', 'right', 'chat:s-2'),
    ).toBeNull()
    const atRightEdge: WorkspaceTab = {
      ...tab,
      screens: ['chat:s-1', CHAT_SCREEN, 'ext:kanban-board'],
    }
    expect(
      withAdjacentChatSwapped(
        atRightEdge,
        'ext:kanban-board',
        'right',
        'chat:s-2',
      ),
    ).toBeNull()
    expect(
      withAdjacentChatSwapped(tab, 'ext:missing', 'right', 'chat:s-2'),
    ).toBeNull()
  })
})

describe('chat draft seeds', () => {
  it('reads only well-formed seeds', () => {
    expect(
      parseChatDrafts({
        chatDrafts: {
          a: { text: 'hi', title: 'KAN-8' },
          b: { text: 3 },
          c: null,
          d: { text: 'x', title: 1 },
        },
      }),
    ).toEqual({ a: { text: 'hi', title: 'KAN-8' }, d: { text: 'x' } })
    expect(parseChatDrafts({ chatDrafts: ['nope'] })).toEqual({})
    expect(parseChatDrafts({})).toEqual({})
  })

  it('keeps a seed only while a tab shows its draft', () => {
    const tabs: WorkspaceTab[] = [
      { id: 'a', columns: 2, screens: ['ext:kanban-board', 'chat:d-1'] },
    ]
    expect(
      liveChatDrafts({ 'd-1': { text: 'a' }, 'd-2': { text: 'b' } }, tabs),
    ).toEqual({ 'd-1': { text: 'a' } })
  })

  it('writes beside the rest of the document', () => {
    expect(
      withChatDrafts({ tabs: [], other: 1 }, { x: { text: 't' } }),
    ).toEqual({
      tabs: [],
      other: 1,
      chatDrafts: { x: { text: 't' } },
    })
  })
})
