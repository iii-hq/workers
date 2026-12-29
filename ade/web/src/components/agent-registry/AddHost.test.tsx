// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  BUILT_IN_HARNESS,
  type HarnessEntry,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import {
  type ModelLibraryRequest,
  onModelLibraryRequest,
} from '@/lib/model-library/open'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const NONE = { agents: [], installs: [] }
const engine = vi.hoisted(() => ({
  calls: [] as string[],
  installed: null as unknown,
  /** Answers of the registry's other functions. */
  answers: {} as Record<string, unknown>,
}))
const ROW = { version: '1.0.0', description: '', authors: [], npm: false }
const LIST = ['aaa', 'gemini', 'opencode'].map((id) => ({
  ...ROW,
  id,
  name: id.toUpperCase(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (fn: string, payload: { search?: string }) => {
      engine.calls.push(fn)
      if (fn === 'acp-client::registry::list')
        return {
          agents: LIST.filter((a) => a.id.includes(payload.search ?? '')),
        }
      if (fn === 'acp-client::registry::installed') return engine.installed
      const answer = engine.answers[fn.split('::').pop() ?? '']
      if (answer) return answer
      if (fn === 'acp-client::agents::list')
        return {
          agents: [
            {
              agent: 'grok',
              harness: 'acp-grok',
              name: 'Grok',
              can_sign_in: true,
            },
          ],
        }
      throw new Error(`no ${fn} in tests`)
    },
  }),
}))
vi.mock('@/lib/registry-search', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  readRegistrySearch: async () => 'automatic',
}))
vi.mock('@/lib/workers-registry', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  fetchRegistryProviders: async () => [
    { name: 'provider-deepseek', version: '1.0.0', description: 'DeepSeek' },
  ],
}))
vi.mock('@/components/chat/AcpSignInDialog', () => ({
  AcpSignInDialog: ({ target }: { target: { name: string } }) => (
    <div data-sign-in>{target.name}</div>
  ),
}))

import { AddHost } from './AddHost'

const harness = (more: Partial<HarnessEntry>): HarnessEntry => ({
  ...BUILT_IN_HARNESS,
  ...more,
})
let root: Root
let host: HTMLElement
const onClose = vi.fn()

/** Lets that much time pass, on a clock of the test's own. */
const settle = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })
async function render(open = true) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <AddHost open={open} onClose={onClose} />
      </TooltipProvider>,
    ),
  )
  await settle(20)
}
const groups = () =>
  [...document.querySelectorAll('[role=dialog] section[aria-labelledby]')]
    .filter((group) => !group.hasAttribute('hidden'))
    .map((group) => group.querySelector('h3')?.textContent)
const rowsOf = () =>
  [...document.querySelectorAll('[data-registry-agent]')].map((row) =>
    row.getAttribute('data-registry-agent'),
  )
async function click(name: string) {
  const button = [...document.querySelectorAll('button')].find(
    (b) => (b.getAttribute('aria-label') ?? b.textContent?.trim()) === name,
  )
  if (!button) throw new Error(`no ${name}`)
  await act(async () => button.click())
}
async function type(words: string) {
  const field = document.querySelector<HTMLInputElement>('[role=dialog] input')
  if (!field) throw new Error('no search')
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(field, words)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await settle(400)
}

beforeEach(() => {
  vi.useFakeTimers()
  engine.calls = []
  engine.installed = NONE
  engine.answers = {}
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  setChatCapabilitiesForTests({
    harnesses: true,
    agentSignIn: true,
    agentRegistry: true,
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      harness({ id: 'acp-grok', name: 'Grok', state: 'sign_in' }),
      harness({ id: 'acp-omp', name: 'omp', state: 'ready' }),
    ],
  })
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.useRealTimers()
  vi.clearAllMocks()
})

it('has what is here first, then main agents, providers and the rest', async () => {
  await render()
  expect(groups()).toEqual([
    'On this computer, not ready yet',
    'Agents',
    'Model providers, for iii’s own chats',
    'More agents',
  ])
  // One that is ready is in the picker already.
  expect(rowsOf()).toEqual(['acp-grok', 'opencode', 'gemini'])
  await click('Show 1 more from the ACP registry')
  expect(rowsOf()).toContain('aaa')
})

it('searches all of it at once', async () => {
  await render()
  await type('aaa')
  expect(rowsOf()).toEqual(['aaa'])
  expect(groups()).toEqual(['Agents'])
  await type('deepseek')
  expect(groups()).toEqual(['Model providers, for iii’s own chats'])
  expect(document.body.textContent).toContain('provider-deepseek')
  await type('nothing like it')
  expect(groups()).toEqual([])
  expect(document.body.textContent).toContain('Nothing fits')
})

it('signs in to an agent that waits, also once it is closed', async () => {
  await render()
  await click('Sign in to Grok')
  expect(onClose).toHaveBeenCalled()
  await render(false)
  expect(document.querySelector('[role=dialog]')).toBeNull()
  expect(document.querySelector('[data-sign-in]')?.textContent).toBe('Grok')
})

it('leads to the providers one has', async () => {
  const asked: ModelLibraryRequest[] = []
  const off = onModelLibraryRequest((request) => asked.push(request))
  await render()
  await click('Those you have')
  off()
  expect(asked).toEqual([{ view: 'library' }])
})

it('has only providers without a worker that installs agents', async () => {
  // Also with an acp-client that signs its agents in.
  setChatCapabilitiesForTests({ harnesses: true, agentSignIn: true })
  await render()
  expect(groups()).toEqual(['Model providers, for iii’s own chats'])
  expect(document.querySelector('h2')?.textContent).toBe('Add a provider')
  expect(document.body.textContent).not.toMatch(/agent/i)
  expect(engine.calls.filter((fn) => fn.startsWith('acp-client'))).toEqual([])
  await type('nothing like it')
  expect(document.body.textContent).toContain('Nothing fits')
})

const version = (version: string) => ({
  name: 'GEMINI',
  version,
  fingerprint: `of-${version}`,
  address: 'https://example.com/gemini',
})
const own = (more: object) => ({
  agents: [{ id: 'gemini', agent: 'reg-gemini', ...more }],
  installs: [],
})
const INSTALL = {
  id: 'gemini',
  name: 'GEMINI',
  version: '1.0.0',
  fingerprint: 'page',
  step: 'downloading',
}

it('shows an install again that was begun and closed', async () => {
  engine.installed = { agents: [], installs: [INSTALL] }
  engine.answers.status = INSTALL
  await render()
  expect(document.body.textContent).toContain('Downloading 1.0.0')
  // Not a second time from the list.
  expect(
    [...document.querySelectorAll('button')].some(
      (b) => b.getAttribute('aria-label') === 'Add GEMINI',
    ),
  ).toBe(false)
  await click('Show: GEMINI')
  expect(document.querySelector('h2')?.textContent).toBe('Installing GEMINI')
  expect(engine.calls).not.toContain('acp-client::registry::show')
})

it('lets a person say yes to one that waits for it', async () => {
  engine.installed = own({ new: version('1.0.0') })
  engine.answers.seen = {}
  await render()
  await click('Use it in chats: GEMINI')
  // A read that comes while the yes is on its way changes nothing here.
  engine.installed = own({ now: version('1.0.0') })
  let probed = (_: unknown) => {}
  engine.answers.probe = new Promise((resolve) => {
    probed = resolve
  })
  await click('Use it in chats')
  expect(document.body.textContent).toContain('Asking GEMINI for its models')
  await act(async () => probed({ agent: 'reg-gemini', state: 'ready' }))
  await render()
  expect(document.body.textContent).toContain('You can pick GEMINI')
  expect(engine.calls).not.toContain('acp-client::registry::show')
  expect(
    engine.calls.filter((fn) => fn === 'acp-client::registry::seen'),
  ).toHaveLength(1)
})

it('has a changed agent once, with the way out', async () => {
  const goose = { state: 'soon', detail: 'Install it again to go on.' } as const
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      harness({ id: 'acp-reg-gemini', name: 'GEMINI', ...goose }),
    ],
  })
  engine.installed = own({ now: version('1.0.0'), changed: true })
  await render()
  const body = () => document.body.textContent ?? ''
  expect(body()).toContain('Its files were changed, so it doesn’t start.')
  expect(body()).not.toContain('Install it again to go on.')
  expect(
    [...document.querySelectorAll('button')].filter(
      (b) => b.getAttribute('aria-label') === 'Install again: GEMINI',
    ),
  ).toHaveLength(1)

  // Installed again, and not in use yet: that is all there is to say of it.
  engine.installed = own({
    now: version('1.0.0'),
    new: version('1.0.0'),
    changed: true,
  })
  await render(false)
  await render()
  expect(body()).toContain('1.0.0 was installed again and waits for you.')
  expect(body()).not.toContain('Install it again to go on.')
  expect(body()).not.toContain('Its files were changed')
})

it.each([
  ['stopped', { ...INSTALL, step: 'failed', stopped: true }, NONE],
  ['taken', { ...INSTALL, step: 'done' }, own({ now: version('1.0.0') })],
  ['removed', { ...INSTALL, step: 'done' }, NONE],
])(
  'says so when another window %s it, and asks nobody',
  async (_, status, installed) => {
    engine.installed = { agents: [], installs: [INSTALL] }
    engine.answers.status = INSTALL
    await render()
    await click('Show: GEMINI')
    engine.answers.status = status
    engine.installed = installed
    await settle(900)
    expect(document.body.textContent).toContain(
      'GEMINI isn’t being installed any more.',
    )
    expect(engine.calls).not.toContain('acp-client::registry::show')
  },
)

it('keeps the overview until the list for the words is there', async () => {
  await render()
  const field = document.querySelector<HTMLInputElement>('[role=dialog] input')
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(field, 'a')
    field?.dispatchEvent(new Event('input', { bubbles: true }))
  })
  expect(rowsOf()).not.toContain('aaa')
})

it('keeps the keyboard at the list that was asked for', async () => {
  await render()
  await click('Show 1 more from the ACP registry')
  expect(document.activeElement?.getAttribute('aria-label')).toBe('More agents')
})

const LIBRARY = {
  id: 'opencode',
  name: 'OPENCODE',
  version: '1.0.0',
  fingerprint: 'f',
  notes: ['It is a library, not a program.'],
  program: {
    address: 'https://registry.npmjs.org/a-library/-/a-library-1.0.0.tgz',
    folder: '/data/acp-agents/opencode/1.0.0',
    npm: { package: 'a-library', packages: 5, list: 'abc' },
    command: [],
    env: {},
  },
}
const starts = () =>
  [...document.querySelectorAll('dt')].find(
    (label) => label.textContent === 'iii starts',
  )?.nextElementSibling?.textContent
const openPage = async (program: object) => {
  engine.answers = {
    show: { ...LIBRARY, program: { ...LIBRARY.program, ...program } },
  }
  await render()
  const row = document.querySelector('[data-registry-agent="opencode"]')
  const button = row?.matches('button') ? row : row?.querySelector('button')
  await act(async () => (button as HTMLElement).click())
  await settle(20)
}

it('says what starts a library, which has no command of its own', async () => {
  await openPage({})
  expect(starts()).toBe('A program of iii’s own, with Node.js')
})

it('names the command of a program', async () => {
  await openPage({ command: ['/data/bin/agent', '--acp'] })
  expect(starts()).toBe('/data/bin/agent --acp')
})

it('shows no program that is not from npm and says no command', async () => {
  await openPage({ npm: null, sha256: 'abc' })
  expect(starts()).toBeUndefined()
  expect(document.querySelector('[data-agent-confirm]')).toBeNull()
})
