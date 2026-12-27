// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import '@/i18n/initialize'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import { LanguageProvider } from '@/i18n/LanguageProvider'
import { saveLanguagePreference, startLanguage } from '@/i18n/language'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { serveLanguageFiles } from '@/test/language-files'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { ConsoleSettingsTab } from './ConsoleSettingsTab'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// No engine here: every call fails, so the seeded stores stand.
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => {
      throw new Error('no engine in tests')
    },
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))

let root: Root | null = null
let host: HTMLElement | null = null

beforeEach(() => {
  setChatCapabilitiesForTests({
    chatSettings: true,
    setDescription: true,
    autocompact: true,
  })
  seedChatSettingsForTests({
    descriptions: { agent_writes: true },
    autocompact: { mode: 'tokens', tokens: 400_000 },
  })
  seedChatProjectsForTests([])
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  const queries = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  })
  act(() => {
    root?.render(
      <LanguageProvider>
        <QueryClientProvider client={queries}>
          <TooltipProvider delay={0}>
            <ConsoleSettingsTab theme="system" onThemeChange={vi.fn()} />
          </TooltipProvider>
        </QueryClientProvider>
      </LanguageProvider>,
    )
  })
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  seedChatSettingsForTests(null)
  seedChatProjectsForTests(null)
})

describe('Settings › Chat on a phone (390 px)', () => {
  // The env-p3 acceptance: "Session descriptions" kept its switch label on
  // one line beside a text column squeezed to a letter a line. The row
  // stacks its control under a 30rem container, as the Auto-compact row
  // beside it does.
  it('stacks the Session descriptions control under 30rem', () => {
    const row = document.getElementById(GENERAL_ANCHOR.sessionDescriptions)
    expect(row?.textContent).toContain('Session descriptions')
    expect(row?.textContent).toContain('Agents keep descriptions up to date')
    expect(row?.getAttribute('data-layout')).toBe('auto')
    expect(
      document
        .getElementById(GENERAL_ANCHOR.autocompact)
        ?.getAttribute('data-layout'),
    ).toBe('auto')
  })
})

describe('Settings › Chat › Auto-compact row', () => {
  const row = () => document.getElementById(GENERAL_ANCHOR.autocompact)

  it('says what applies once the settings are read', () => {
    expect(row()?.textContent).toContain(
      "At 400k, or the model's limit if sooner.",
    )
  })

  it('claims nothing before the settings are read, then says it', () => {
    act(() => seedChatSettingsForTests(null))
    expect(row()?.textContent).toBe('Auto-compactOpen')
    expect(row()?.textContent).not.toContain('Off')
    act(() =>
      seedChatSettingsForTests({
        descriptions: { agent_writes: true },
        autocompact: { mode: 'off' },
      }),
    )
    expect(row()?.textContent).toContain(
      "Off. Chats compact at the model's limit.",
    )
  })
})

// claude-code-skip-permissions §5: the global switch sits beside the Claude
// Code account settings, on an engine where D8 holds.
describe('Settings › Chat › Skip permission prompts', () => {
  const engineWithClaudeCode = (claudeCode: boolean) =>
    act(() => {
      setChatCapabilitiesForTests({
        chatSettings: true,
        setDescription: true,
        autocompact: true,
        harnessRetry: true,
        harnesses: true,
      })
      setHarnessCatalogForTests({
        default: 'iii',
        harnesses: [
          BUILT_IN_HARNESS,
          {
            id: 'claude-code',
            name: 'Claude Code',
            description: '',
            worker: 'provider-claude-code',
            state: 'ready',
            capabilities: ALL_HARNESS_CAPABILITIES,
          },
        ],
      })
      seedChatSettingsForTests({
        descriptions: { agent_writes: true },
        autocompact: { mode: 'tokens', tokens: 400_000 },
        ...(claudeCode ? { claude_code: { skip_permissions: false } } : {}),
      })
    })

  it('follows the Claude Code accounts row', () => {
    engineWithClaudeCode(true)
    const accounts = document.getElementById(GENERAL_ANCHOR.claudeAccounts)
    expect(accounts?.textContent).toContain('Claude Code accounts')
    expect(accounts?.nextElementSibling?.id).toBe(
      GENERAL_ANCHOR.skipPermissions,
    )
    expect(
      document.getElementById(GENERAL_ANCHOR.skipPermissions)?.textContent,
    ).toContain('Skip permission prompts')
  })

  it('is absent on a harness without claude_code (D8)', () => {
    engineWithClaudeCode(false)
    expect(
      document.getElementById(GENERAL_ANCHOR.claudeAccounts),
    ).not.toBeNull()
    expect(document.getElementById(GENERAL_ANCHOR.skipPermissions)).toBeNull()
  })
})

describe('Settings › Language', () => {
  const texts = () =>
    [...(host?.querySelectorAll('h2, h3, [data-slot="button"]') ?? [])]
      .map((element) => element.textContent)
      .join('|')

  it('changes the page while it is open, and back', async () => {
    serveLanguageFiles()
    await act(() => startLanguage())
    const english = host?.textContent
    expect(texts()).toContain('Notifications')

    await act(async () => {
      saveLanguagePreference('de')
      await vi.waitFor(() =>
        expect(host?.querySelector('[lang="de"]')).toBeTruthy(),
      )
    })
    // The page says it is German; the rest of the console is English.
    expect(document.documentElement.lang).toBe('en')
    expect(texts()).toContain('Benachrichtigungen')
    expect(texts()).toContain('Ton abspielen')
    // The values in a dropdown, and what a screen reader hears.
    expect(
      host?.querySelector('[aria-label="Neuer Chat startet als"]')?.textContent,
    ).toContain('Leerer Chat')
    // Not translated yet: English, never empty or a key.
    expect(host?.textContent).toContain('Auto-compact')

    await act(async () => {
      saveLanguagePreference('en')
      await vi.waitFor(() =>
        expect(host?.querySelector('[lang="en"]')).toBeTruthy(),
      )
    })
    expect(host?.textContent).toBe(english)
  })

  it('changes an error that stands there, too', async () => {
    serveLanguageFiles()
    await act(() => startLanguage())
    const row = () =>
      document.getElementById(GENERAL_ANCHOR.sessionDescriptions)
    await act(async () => {
      document
        .getElementById(`${GENERAL_ANCHOR.sessionDescriptions}-switch`)
        ?.click()
    })
    await vi.waitFor(() => expect(row()?.textContent).toContain('Not saved: '))
    await act(async () => {
      saveLanguagePreference('de')
      await vi.waitFor(() =>
        expect(host?.querySelector('[lang="de"]')).toBeTruthy(),
      )
    })
    expect(row()?.textContent).toContain('Nicht gespeichert: ')
    expect(row()?.textContent).not.toContain('Not saved')
    await act(async () => saveLanguagePreference('en'))
  })

  it('says so when the language could not be loaded', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    vi.stubGlobal('fetch', async () => new Response('', { status: 404 }))
    vi.resetModules()
    // A page of its own: the one above has the German file already.
    const { startLanguage: start } = await import('@/i18n/language')
    await import('@/i18n/initialize')
    const { LanguageRow } = await import('./LanguageRow')
    const { LanguageProvider: Provider } = await import(
      '@/i18n/LanguageProvider'
    )
    const { createRoot: createOwnRoot } = await import('react-dom/client')
    const { act: ownAct } = await import('react')
    const place = document.createElement('div')
    const own = createOwnRoot(place)
    localStorage.setItem('iii-language', 'de')
    await start()
    await ownAct(async () =>
      own.render(
        <Provider>
          <LanguageRow />
        </Provider>,
      ),
    )
    expect(place.querySelector('[role="status"]')?.textContent).toContain(
      'could not be loaded',
    )
    await ownAct(async () => own.unmount())
  })

  afterEach(() => {
    localStorage.removeItem('iii-language')
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
  })
})
