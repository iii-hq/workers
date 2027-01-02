import { afterEach, describe, expect, it, vi } from 'vitest'
import { BACKGROUND_FUNCTION_SUFFIXES } from '@/components/chat/background/background-items'
import { AGENT_OPTIONS_SUFFIXES } from './backend/acp-options'
import {
  CAPABILITY_FUNCTIONS,
  CAPABILITY_QUESTIONS,
  capabilitiesFromCatalog,
  getChatCapabilities,
  refreshChatCapabilities,
  setChatCapabilitiesForTests,
} from './chat-capabilities'
import {
  forgetEngineFunctions,
  resetEngineFunctionsForTests,
} from './engine-functions'

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  on: vi.fn(),
  observe: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ ...mocks, browserId: 'tab' }),
}))

/** The engine of chat-projects D37: the control plane is internal. */
const DEFAULT_LIST = [
  'harness::projects::list',
  'harness::set-description',
  'harness::projects::on-changed',
  'harness::chat-settings::on-changed',
  'harness::link',
]
const INTERNAL = [
  'harness::folders::list',
  'harness::folders::upsert',
  'harness::projects::create',
  'harness::projects::assign',
  'harness::context-items',
  'harness::chat-settings::get',
  'harness::chat-settings::set',
  'session::patch-meta',
  'harness::side-chat::open',
]
/** What the engine answers: its filters narrow, together. */
function answer(ids: string[], { prefix = '', search = '' } = {}) {
  return {
    functions: ids
      .filter((id) => id.startsWith(prefix) && id.includes(search))
      .map((function_id) => ({ function_id })),
  }
}
function engineList(
  payload: {
    include_internal?: boolean
    prefix?: string
    search?: string
  } = {},
) {
  return answer(
    payload.include_internal ? [...DEFAULT_LIST, ...INTERNAL] : DEFAULT_LIST,
    payload,
  )
}

describe('chat capabilities (spec §0.2)', () => {
  afterEach(() => {
    setChatCapabilitiesForTests(null)
    // Each test has an engine of its own.
    resetEngineFunctionsForTests()
  })

  it('reads the catalogue with internal functions, where the control plane is (D37)', async () => {
    mocks.call.mockReset()
    mocks.call.mockImplementation((_id: string, payload: object) =>
      Promise.resolve(engineList(payload)),
    )
    const caps = await refreshChatCapabilities()
    for (const [fn, payload] of mocks.call.mock.calls) {
      expect(fn).toBe('engine::functions::list')
      expect(payload.include_internal).toBe(true)
      // Never the whole list: it is megabytes with many workers.
      expect(payload.prefix || payload.search).toBeTruthy()
    }
    expect(caps).toEqual({
      loaded: true,
      patchMeta: true,
      folders: true,
      projects: true,
      setDescription: true,
      contextItems: true,
      links: true,
      chatSettings: true,
      sideChats: true,
      harnessRetry: false,
      tmuxAccounts: false,
      tmuxCredential: false,
      claudeAccounts: false,
      autocompact: false,
      harnesses: false,
      harnessModels: false,
      sessionPreview: false,
      agentSignIn: false,
      regenerateTitle: false,
      adoptHarnesses: [],
      sessionHarnesses: [],
      backgroundHarnesses: [],
      optionHarnesses: [],
    })
  })

  it('takes the first answer though a second read has begun, and no older one after it', async () => {
    const answers: ((ids: string[]) => void)[] = []
    mocks.call.mockReset()
    mocks.call.mockImplementation(
      () =>
        new Promise((resolve) =>
          answers.push((ids) =>
            resolve({ functions: ids.map((id) => ({ function_id: id })) }),
          ),
        ),
    )
    const reads = [1, 2, 3].map(() => {
      // Else all three take the one answer.
      forgetEngineFunctions()
      return refreshChatCapabilities()
    })
    const asked = CAPABILITY_QUESTIONS.length
    await vi.waitFor(() => expect(answers).toHaveLength(3 * asked))
    /** Answers every question of the nth read. */
    const answerRead = (nth: number, ids: string[]) => {
      for (const answer of answers.slice(nth * asked, (nth + 1) * asked))
        answer(ids)
    }
    answerRead(0, ['harness::retry'])
    expect(await reads[0]).toMatchObject({ loaded: true, harnessRetry: true })
    answerRead(2, ['harness::retry', 'session::patch-meta'])
    expect(await reads[2]).toMatchObject({ patchMeta: true })
    answerRead(1, [])
    expect(await reads[1]).toMatchObject({
      harnessRetry: true,
      patchMeta: true,
    })
  })

  it('asks for every function it looks for, in a few questions', async () => {
    expect(CAPABILITY_QUESTIONS).toHaveLength(6)
    const ids = [
      ...Object.values(CAPABILITY_FUNCTIONS),
      'one::harness::adopt',
      'two::harness::sessions',
      ...Object.values(BACKGROUND_FUNCTION_SUFFIXES).map((s) => `three${s}`),
      ...Object.values(AGENT_OPTIONS_SUFFIXES).map((s) => `four${s}`),
    ]
    mocks.call.mockReset()
    mocks.call.mockImplementation(async (_id: string, payload: object) =>
      answer([...ids, 'other::function'], payload),
    )
    const caps = await refreshChatCapabilities()
    expect(caps).toEqual(
      capabilitiesFromCatalog({
        functions: ids.map((function_id) => ({ function_id })),
      }),
    )
    const { adoptHarnesses, sessionHarnesses, ...rest } = caps
    expect(adoptHarnesses).toEqual(['one'])
    expect(sessionHarnesses).toEqual(['two'])
    expect(rest.backgroundHarnesses).toEqual(['three'])
    expect(rest.optionHarnesses).toEqual(['four'])
    expect(Object.values(rest)).not.toContain(false)
  })

  it('turns each feature on only when its function is in the catalogue', () => {
    const caps = capabilitiesFromCatalog({
      functions: [
        { function_id: 'session::patch-meta' },
        { function_id: 'harness::projects::create' },
        { function_id: 'harness::projects::list' },
        { function_id: 'harness::context-items' },
        { function_id: 'harness::side-chat::open' },
      ],
    })
    expect(caps).toEqual({
      loaded: true,
      patchMeta: true,
      folders: false,
      projects: true,
      setDescription: false,
      contextItems: true,
      links: false,
      chatSettings: false,
      sideChats: true,
      harnessRetry: false,
      tmuxAccounts: false,
      tmuxCredential: false,
      claudeAccounts: false,
      autocompact: false,
      harnesses: false,
      harnessModels: false,
      sessionPreview: false,
      agentSignIn: false,
      regenerateTitle: false,
      adoptHarnesses: [],
      sessionHarnesses: [],
      backgroundHarnesses: [],
      optionHarnesses: [],
    })
  })

  it('turns the listed sessions preview on with acp-client::sessions::preview', () => {
    expect(
      capabilitiesFromCatalog({
        functions: [{ function_id: 'acp-client::sessions::preview' }],
      }).sessionPreview,
    ).toBe(true)
    expect(
      capabilitiesFromCatalog({
        functions: [{ function_id: 'acp-opencode::harness::sessions' }],
      }).sessionPreview,
    ).toBe(false)
  })

  it('turns the ACP sign-in buttons on with acp-client::sign_in::start', () => {
    expect(CAPABILITY_FUNCTIONS.agentSignIn).toBe('acp-client::sign_in::start')
    expect(
      capabilitiesFromCatalog({
        functions: [{ function_id: 'acp-client::sign_in::start' }],
      }).agentSignIn,
    ).toBe(true)
    expect(
      capabilitiesFromCatalog({
        functions: [{ function_id: 'acp-client::agents::list' }],
      }).agentSignIn,
    ).toBe(false)
  })

  it('lists the harnesses that can continue a session', () => {
    const caps = capabilitiesFromCatalog({
      functions: [
        { function_id: 'acp-x::harness::adopt' },
        { function_id: 'acp-codex::harness::adopt' },
        { function_id: 'acp-codex::harness::describe' },
      ],
    })
    expect(caps.adoptHarnesses).toEqual(['acp-codex', 'acp-x'])
    expect(capabilitiesFromCatalog(engineList()).adoptHarnesses).toEqual([])
  })

  it('lists the harnesses whose agents list their own sessions', () => {
    const caps = capabilitiesFromCatalog({
      functions: [
        { function_id: 'acp-opencode::harness::sessions' },
        { function_id: 'acp-codex::harness::sessions' },
        { function_id: 'acp-codex::harness::adopt' },
      ],
    })
    expect(caps.sessionHarnesses).toEqual(['acp-codex', 'acp-opencode'])
    expect(caps.adoptHarnesses).toEqual(['acp-codex'])
    expect(capabilitiesFromCatalog(engineList()).sessionHarnesses).toEqual([])
  })

  it('lists the harnesses with all four of their internal background functions (chat harnesses H26)', () => {
    const four = (harness: string) =>
      ['list', 'read', 'stop', 'on-changed'].map((name) => ({
        function_id: `${harness}::background::${name}`,
      }))
    const caps = (functions: Array<{ function_id: string }>) =>
      capabilitiesFromCatalog({ functions }).backgroundHarnesses
    expect(caps([...four('codex'), ...four('claude-code')])).toEqual([
      'claude-code',
      'codex',
    ])
    // The tray calls list, read and stop and observes on-changed: any one
    // missing (an older or partial worker) leaves the harness out.
    const all = four('claude-code')
    for (const missing of all) {
      const rest = all.filter((row) => row !== missing)
      expect(caps(rest), missing.function_id).toEqual([])
    }
    expect(capabilitiesFromCatalog(engineList()).backgroundHarnesses).toEqual(
      [],
    )
  })

  it('lists the harnesses with all four of their internal options functions', () => {
    const four = (harness: string) =>
      ['get', 'set', 'reset', 'on-changed'].map((name) => ({
        function_id: `${harness}::harness::options::${name}`,
      }))
    const caps = (functions: Array<{ function_id: string }>) =>
      capabilitiesFromCatalog({ functions }).optionHarnesses
    expect(caps([...four('acp-opencode'), ...four('acp-codex')])).toEqual([
      'acp-codex',
      'acp-opencode',
    ])
    // An older acp-client, or one missing any of the four: no control.
    const all = four('acp-codex')
    for (const missing of all) {
      const rest = all.filter((row) => row !== missing)
      expect(caps(rest), missing.function_id).toEqual([])
    }
    expect(capabilitiesFromCatalog(engineList()).optionHarnesses).toEqual([])
  })

  it('reads harness::projects::list alone as the old folder catalogue, not projects', () => {
    const caps = capabilitiesFromCatalog({
      functions: [{ function_id: 'harness::projects::list' }],
    })
    expect(caps.projects).toBe(false)
  })

  it('names the function of every feature', () => {
    expect(CAPABILITY_FUNCTIONS).toMatchObject({
      folders: 'harness::folders::list',
      setDescription: 'harness::set-description',
      chatSettings: 'harness::chat-settings::get',
    })
  })

  it('turns Claude Code accounts on with retry, the credential and patch-meta together', () => {
    const ids = [
      'harness::retry',
      'tmux::accounts::list',
      'tmux::accounts::credential',
      'session::patch-meta',
    ]
    const with_ = (list: string[]) =>
      capabilitiesFromCatalog({
        functions: list.map((function_id) => ({ function_id })),
      }).claudeAccounts
    expect(with_(ids)).toBe(true)
    // Never written through set-meta: no patch-meta, no accounts.
    expect(with_(ids.filter((id) => id !== 'session::patch-meta'))).toBe(false)
    expect(with_(ids.filter((id) => id !== 'harness::retry'))).toBe(false)
    setChatCapabilitiesForTests({ harnessRetry: true, tmuxCredential: true })
    expect(getChatCapabilities().claudeAccounts).toBe(false)
    setChatCapabilitiesForTests({
      harnessRetry: true,
      tmuxCredential: true,
      patchMeta: true,
    })
    expect(getChatCapabilities().claudeAccounts).toBe(true)
  })

  it('turns the harness chip and the harness model list on with their functions (chat harnesses M2)', () => {
    expect(CAPABILITY_FUNCTIONS.harnesses).toBe('harness::harnesses::list')
    expect(CAPABILITY_FUNCTIONS.harnessModels).toBe(
      'harness::harnesses::models',
    )
    const caps = (ids: string[]) =>
      capabilitiesFromCatalog({
        functions: ids.map((function_id) => ({ function_id })),
      })
    expect(caps(['harness::harnesses::list'])).toMatchObject({
      harnesses: true,
      harnessModels: false,
    })
    expect(
      caps(['harness::harnesses::list', 'harness::harnesses::models']),
    ).toMatchObject({ harnesses: true, harnessModels: true })
    expect(caps([])).toMatchObject({ harnesses: false, harnessModels: false })
  })

  it('turns auto-compact on with harness::autocompact::models, read with internal functions (D168)', async () => {
    expect(CAPABILITY_FUNCTIONS.autocompact).toBe(
      'harness::autocompact::models',
    )
    const without = capabilitiesFromCatalog({
      functions: [
        { function_id: 'harness::chat-settings::get' },
        { function_id: 'harness::autocompact::log' },
      ],
    })
    expect(without.autocompact).toBe(false)
    // Internal (agents denied): only a read with `include_internal` sees it.
    mocks.call.mockReset()
    mocks.call.mockImplementation((_id: string, payload: object) => {
      const list = engineList(payload)
      if ((payload as { include_internal?: boolean }).include_internal) {
        list.functions.push({ function_id: 'harness::autocompact::models' })
      }
      return Promise.resolve(list)
    })
    expect((await refreshChatCapabilities()).autocompact).toBe(true)
  })

  it('is off until read, and a test can pin an answer', () => {
    expect(getChatCapabilities().loaded).toBe(false)
    setChatCapabilitiesForTests({ projects: true })
    expect(getChatCapabilities()).toMatchObject({
      loaded: true,
      projects: true,
      patchMeta: false,
    })
  })
})
