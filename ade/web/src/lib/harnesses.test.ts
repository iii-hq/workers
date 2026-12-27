import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_CATALOG,
  BUILT_IN_HARNESS,
  compactIsCommand,
  conversationHarnessId,
  getHarnessCatalog,
  harnessEntry,
  harnessPickable,
  harnessStateLabel,
  harnessSwitchBlock,
  parseHarnessCatalog,
  refreshHarnessCatalog,
  sessionHarnessId,
  setHarnessCatalogForTests,
} from './harnesses'

const mocks = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))

/** harness::harnesses::list with iii and a fake harness in each state (the M1 e2e). */
const LIST = {
  default: 'iii',
  harnesses: [
    {
      id: 'iii',
      name: 'iii',
      description: 'Built in: any model, this engine’s functions, profiles',
      worker: 'harness',
      state: 'ready',
      capabilities: {
        model: true,
        effort: true,
        profiles: true,
        attachments: true,
        compact: true,
        stop: true,
      },
    },
    {
      id: 'alpha',
      name: 'Fake alpha',
      description: 'A test-only harness',
      worker: 'fake-alpha',
      state: 'ready',
      capabilities: { model: true, stop: true },
    },
    {
      id: 'beta',
      name: 'Fake beta',
      description: 'A test-only harness',
      worker: 'fake-beta',
      state: 'sign_in',
      detail: 'Run beta login on this computer',
      capabilities: { model: true, stop: true },
    },
    {
      id: 'gamma',
      name: 'Fake gamma',
      worker: 'fake-gamma',
      state: 'install',
      capabilities: { stop: true },
    },
    { id: 'delta', name: 'Fake delta', state: 'soon' },
  ],
}

describe('the harness catalogue (chat harnesses M2)', () => {
  afterEach(() => {
    setHarnessCatalogForTests(null)
    mocks.call.mockReset()
  })

  it('reads the four states and each harness’s controls, a missing control as unsupported', () => {
    const catalog = parseHarnessCatalog(LIST)
    expect(catalog.default).toBe('iii')
    expect(catalog.harnesses.map((h) => [h.id, h.state])).toEqual([
      ['iii', 'ready'],
      ['alpha', 'ready'],
      ['beta', 'sign_in'],
      ['gamma', 'install'],
      ['delta', 'soon'],
    ])
    expect(catalog.harnesses[0].capabilities).toEqual(ALL_HARNESS_CAPABILITIES)
    expect(catalog.harnesses[1].capabilities).toEqual({
      model: true,
      effort: false,
      profiles: false,
      attachments: false,
      compact: false,
      stop: true,
      switch_from: false,
      switch_to: false,
      background: false,
    })
    expect(catalog.harnesses[2].detail).toBe('Run beta login on this computer')
    // No worker named: the id stands in, as the describe contract defaults it.
    expect(catalog.harnesses[4].worker).toBe('delta')
    expect(catalog.harnesses[4].description).toBe('')
  })

  it('reads the two switch flags, false when absent, and never for iii', () => {
    const catalog = parseHarnessCatalog({
      harnesses: [
        {
          id: 'codex',
          name: 'Codex',
          state: 'ready',
          capabilities: { switch_from: true, switch_to: true },
        },
        {
          id: 'old',
          name: 'Old',
          state: 'ready',
          capabilities: { stop: true },
        },
      ],
    })
    expect(catalog.harnesses[0].capabilities).toMatchObject({
      switch_from: true,
      switch_to: true,
    })
    expect(catalog.harnesses[1].capabilities).toMatchObject({
      switch_from: false,
      switch_to: false,
    })
    expect(ALL_HARNESS_CAPABILITIES).toMatchObject({
      switch_from: false,
      switch_to: false,
    })
    expect(BUILT_IN_HARNESS.capabilities).toMatchObject({
      switch_from: false,
      switch_to: false,
    })
  })

  it('reads the background flag (H26), false when absent, and never for iii or an unlisted harness', () => {
    const catalog = parseHarnessCatalog({
      harnesses: [
        {
          id: 'claude-code',
          name: 'Claude Code',
          state: 'ready',
          capabilities: { background: true, stop: true },
        },
        {
          id: 'codex',
          name: 'Codex',
          state: 'ready',
          capabilities: { stop: true },
        },
        {
          id: 'odd',
          name: 'Odd',
          state: 'ready',
          capabilities: { background: 'yes' },
        },
      ],
    })
    expect(catalog.harnesses.map((h) => h.capabilities.background)).toEqual([
      true,
      false,
      false,
    ])
    expect(ALL_HARNESS_CAPABILITIES.background).toBe(false)
    expect(BUILT_IN_HARNESS.capabilities.background).toBe(false)
    expect(harnessEntry(catalog, 'gone').capabilities.background).toBe(false)
  })

  it('reads a state it does not know as Soon, and leaves out rows without an id or seen before', () => {
    const catalog = parseHarnessCatalog({
      default: 'iii',
      harnesses: [
        { id: 'iii', name: 'iii', state: 'ready' },
        { id: 'next', name: 'Next', state: 'paused' },
        { name: 'No id', state: 'ready' },
        { id: 'next', name: 'Again', state: 'ready' },
        'junk',
      ],
    })
    expect(catalog.harnesses.map((h) => [h.id, h.state, h.name])).toEqual([
      ['iii', 'ready', 'iii'],
      ['next', 'soon', 'Next'],
    ])
  })

  it('reads a harness’s mark and own icon, and leaves out ones it can’t use', () => {
    const svg = '<svg viewBox="0 0 16 16"><path d="M0 0h16v16H0z"/></svg>'
    const catalog = parseHarnessCatalog({
      harnesses: [
        { id: 'iii', name: 'iii', state: 'ready' },
        {
          id: 'claude-tmux',
          name: 'Claude Code (tmux)',
          state: 'ready',
          mark: 'claude-code',
          icon_svg: `  ${svg}\n`,
        },
        {
          id: 'odd',
          name: 'Odd',
          state: 'ready',
          mark: 'Claude Code',
          icon_svg: '<img src=x>',
        },
      ],
    })
    const [iii, tmux, odd] = catalog.harnesses
    expect([iii.mark, iii.icon_svg]).toEqual([undefined, undefined])
    expect([tmux.mark, tmux.icon_svg]).toEqual(['claude-code', svg])
    expect(odd).toMatchObject({ id: 'odd', state: 'ready' })
    expect('mark' in odd || 'icon_svg' in odd).toBe(false)
  })

  it('reads what to know before the first message, whole or not at all', () => {
    const read = (fields: object) => {
      const row = { id: 'a', state: 'ready', ...fields }
      const [entry] = parseHarnessCatalog({ harnesses: [row] }).harnesses
      return [entry.notice, entry.full_only]
    }
    const words = 'Runs on your own account.'
    expect(
      read({
        notice: { text: ` ${words} `, url: 'https://example.com/plans' },
        full_only: true,
      }),
    ).toEqual([
      { text: words, url: new URL('https://example.com/plans') },
      true,
    ])
    expect(read({ notice: { text: words, url: null } })).toEqual([
      { text: words },
      undefined,
    ])
    // What an older harness worker answers.
    expect(read({})).toEqual([undefined, undefined])
    for (const notice of [
      words,
      [words],
      { text: ' ' },
      { text: 7 },
      { text: words, url: 'http://example.com' },
      { text: words, url: 'javascript:alert(1)' },
      { text: words, url: 7 },
    ])
      expect(read({ notice, full_only: 'true' })).toEqual([
        undefined,
        undefined,
      ])
  })

  it('runs /compact as iii’s command only in iii; another harness gets it as a prompt (H21)', () => {
    const takes = { ...ALL_HARNESS_CAPABILITIES }
    const refuses = { ...ALL_HARNESS_CAPABILITIES, compact: false }
    expect(compactIsCommand('iii', takes)).toBe(true)
    expect(compactIsCommand('claude-code', takes)).toBe(false)
    expect(compactIsCommand('claude-code', refuses)).toBe(false)
    expect(compactIsCommand('iii', refuses)).toBe(false)
  })

  it('falls back to iii alone when the answer lists nothing', () => {
    expect(parseHarnessCatalog(null)).toBe(BUILT_IN_CATALOG)
    expect(parseHarnessCatalog({ harnesses: [] })).toBe(BUILT_IN_CATALOG)
  })

  it('shows the default as Default, and lets only a ready harness be picked', () => {
    const catalog = parseHarnessCatalog(LIST)
    expect(
      catalog.harnesses.map((h) => [
        harnessStateLabel(h, catalog.default),
        harnessPickable(h),
      ]),
    ).toEqual([
      ['Default', true],
      ['Ready', true],
      ['Sign in', false],
      ['Install', false],
      ['Soon', false],
    ])
    // Settings shows the state alone; the default has its own row there.
    expect(harnessStateLabel(catalog.harnesses[0], '')).toBe('Ready')
  })

  it('says Not ready, not Soon, of one that says why it can’t be used', () => {
    const goose = { id: 'acp-reg-goose', name: 'goose', state: 'soon' }
    const catalog = parseHarnessCatalog({
      harnesses: [
        { ...goose, detail: 'Install it again to go on.' },
        { ...goose, id: 'acp-later' },
      ],
    })
    const words = catalog.harnesses
      .filter((h) => h.id !== 'iii')
      .map((h) => harnessStateLabel(h, ''))
    expect(words).toEqual(['Not ready', 'Soon'])
  })

  it('reads a session’s harness as its own, else the agent that made it, else none (iii, D6)', () => {
    expect(sessionHarnessId({ harness: 'iii', metadata: { agent: 'x' } })).toBe(
      'iii',
    )
    expect(sessionHarnessId({ metadata: { agent: 'claude-code' } })).toBe(
      'claude-code',
    )
    expect(sessionHarnessId({ metadata: {} })).toBeUndefined()
    expect(conversationHarnessId({})).toBe('iii')
    expect(conversationHarnessId({ harness: 'claude-code' })).toBe(
      'claude-code',
    )
  })

  it('names a harness the catalogue doesn’t list by its id, with every control', () => {
    const entry = harnessEntry(parseHarnessCatalog(LIST), 'claude-code')
    expect(entry).toMatchObject({ id: 'claude-code', name: 'claude-code' })
    expect(entry.capabilities).toEqual(ALL_HARNESS_CAPABILITIES)
    expect(harnessEntry(BUILT_IN_CATALOG, 'iii').name).toBe('iii')
  })

  it('reads harness::harnesses::list, and keeps the last answer when a read fails', async () => {
    mocks.call.mockResolvedValueOnce(LIST)
    await refreshHarnessCatalog()
    expect(mocks.call).toHaveBeenCalledWith('harness::harnesses::list', {})
    expect(getHarnessCatalog().harnesses).toHaveLength(5)
    mocks.call.mockRejectedValueOnce(new Error('timeout'))
    await refreshHarnessCatalog()
    expect(getHarnessCatalog().harnesses).toHaveLength(5)
  })

  it('shares the read in flight, or with `fresh` reads again after it', async () => {
    let answer: (value: unknown) => void = () => undefined
    mocks.call.mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const first = refreshHarnessCatalog()
    expect(refreshHarnessCatalog()).toBe(first)
    mocks.call.mockResolvedValueOnce({ ...LIST, default: 'alpha' })
    const fresh = refreshHarnessCatalog(true)
    answer(LIST)
    expect((await first).default).toBe('iii')
    expect((await fresh).default).toBe('alpha')
    expect(mocks.call).toHaveBeenCalledTimes(2)
  })
})

describe('switching a started chat', () => {
  const catalog = parseHarnessCatalog({
    default: 'iii',
    harnesses: [
      { id: 'iii', name: 'iii', state: 'ready' },
      {
        id: 'codex',
        name: 'Codex',
        state: 'ready',
        capabilities: { switch_from: true, switch_to: true },
      },
      {
        id: 'claude-code',
        name: 'Claude Code',
        state: 'ready',
        capabilities: { switch_from: true, switch_to: true },
      },
      {
        id: 'pinned',
        name: 'Pinned',
        state: 'ready',
        capabilities: { switch_to: true },
      },
    ],
  })
  const [iii, , claude] = catalog.harnesses
  const idle = { idle: true }

  it('lets an idle chat move between agents that both switch', () => {
    expect(
      harnessSwitchBlock(catalog, { ...idle, harness: 'codex' }, claude),
    ).toBeNull()
  })
  it('keeps iii, legacy and sub-agent chats where they are', () => {
    for (const chat of [
      { ...idle },
      { ...idle, harness: 'iii' },
      { ...idle, harness: 'claude-code', legacyHarness: true },
      { ...idle, harness: 'codex', parentId: 'parent' },
    ]) {
      expect(harnessSwitchBlock(catalog, chat, claude)).toBe(
        'This chat can’t switch yet',
      )
    }
  })
  it('lets a chat leave an agent the catalogue no longer lists', () => {
    expect(
      harnessSwitchBlock(
        catalog,
        { ...idle, harness: 'removed-agent' },
        claude,
      ),
    ).toBeNull()
  })
  it('names a listed harness that cannot hand a chat over', () => {
    expect(
      harnessSwitchBlock(catalog, { ...idle, harness: 'pinned' }, claude),
    ).toBe('Pinned can’t hand this chat over')
  })
  it('waits for the turn to finish', () => {
    expect(
      harnessSwitchBlock(catalog, { idle: false, harness: 'codex' }, claude),
    ).toBe('Wait for the current turn to finish')
  })
  it('names a target that cannot take a chat over, iii included', () => {
    expect(
      harnessSwitchBlock(catalog, { ...idle, harness: 'codex' }, iii),
    ).toBe('iii can’t take over a chat yet')
  })
  it('enables no row before the catalogue loads', () => {
    for (const row of BUILT_IN_CATALOG.harnesses) {
      expect(
        harnessSwitchBlock(
          BUILT_IN_CATALOG,
          { ...idle, harness: 'codex' },
          row,
        ),
      ).not.toBeNull()
    }
  })
})
