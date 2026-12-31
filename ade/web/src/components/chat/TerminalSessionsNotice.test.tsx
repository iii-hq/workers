// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/** The engine: provider-claude-code's list, and the import that continues one. */
const engine = vi.hoisted(() => ({
  calls: [] as [string, unknown][],
  answer: null as unknown,
  onImport: null as null | (() => Promise<unknown>),
  changed: null as null | (() => void),
  missing: false,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'b1',
    on: (_id: string, handler: () => void) => {
      engine.changed = handler
      return () => {
        engine.changed = null
      }
    },
    observe: () => () => undefined,
    call: async (fn: string, payload: unknown) => {
      engine.calls.push([fn, payload])
      if (fn === 'ade::conversations::import') return engine.onImport?.()
      if (fn.startsWith('claude-code::terminals::') && !engine.missing) {
        return engine.answer
      }
      throw Object.assign(new Error('not found'), {
        code: 'function_not_found',
      })
    },
  }),
}))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))

import { seedTerminalSessionsForTests } from '@/lib/terminal-sessions'
import {
  TerminalSessionsButton,
  TerminalSessionsNotice,
} from './TerminalSessionsNotice'

const row = (id: string, title: string) => ({
  agent_session_id: id,
  title,
  cwd: '/w/acme-web',
  started_at_ms: Date.now() - 120_000,
})
const asking = (...sessions: unknown[]) => ({ ask: true, sessions })

let root: Root
let host: HTMLElement
const opened = vi.fn()

function engineWith(state: 'ready' | 'sign_in') {
  setChatCapabilitiesForTests({
    harnesses: true,
    adoptHarnesses: ['claude-code'],
  })
  setHarnessCatalogForTests({
    default: 'claude-code',
    harnesses: [
      {
        id: 'claude-code',
        name: 'Claude Code',
        description: '',
        worker: 'provider-claude-code',
        state,
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
    ],
  })
}

beforeEach(() => {
  Object.assign(engine, {
    calls: [],
    answer: asking(),
    onImport: null,
    missing: false,
  })
  opened.mockReset()
  seedTerminalSessionsForTests(null)
  engineWith('ready')
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
})

const show = () =>
  act(async () => {
    root.render(
      <TooltipProvider>
        <TerminalSessionsNotice onOpened={opened} />
      </TooltipProvider>,
    )
  })
const button = (name: string) =>
  [...document.querySelectorAll<HTMLElement>('button, [role=menuitem]')].find(
    (b) => (b.getAttribute('aria-label') ?? b.textContent ?? '') === name,
  )
const click = (name: string) =>
  act(async () => {
    const found = button(name)
    if (!found) throw new Error(`no button "${name}" in ${host.textContent}`)
    found.click()
  })
const called = (fn: string) =>
  engine.calls.filter(([id]) => id === fn).map(([, payload]) => payload)

// Prevents: an open page that shows a new session only after a reload.
it('asks about a session when the worker says there is one', async () => {
  await show()
  expect(host.textContent).toBe('')
  engine.answer = asking(row('s1', '# Fix the login redirect\nmore'))
  await act(async () => engine.changed?.())
  expect(host.textContent).toContain('Claude Code is open in a terminal')
  expect(host.textContent).toContain('Fix the login redirect')
  expect(host.textContent).not.toContain('more')
  expect(host.textContent).toContain('acme-web · 2m ago')
})

// Prevents: "Continue here" that copies the session, makes two chats, or
// leaves the person where they were.
it('continues the session in Claude Code and opens its chat', async () => {
  engine.answer = asking(row('s1', 'Fix the login redirect'))
  let made: (v: unknown) => void = () => undefined
  engine.onImport = () => new Promise((resolve) => (made = resolve))
  await show()
  await click('Continue here')
  // The worker already dropped it: the notice stays until the chat opens.
  engine.answer = asking()
  await act(async () => engine.changed?.())
  expect(host.textContent).toContain('Opening the chat…')
  expect(button('Not now')).toBeUndefined()
  await act(async () => made({ session_id: 'chat-1' }))
  expect(called('ade::conversations::import')).toEqual([
    { source: 'claude-code', id: 's1', continue_in: 'claude-code' },
  ])
  expect(opened.mock.calls).toEqual([['chat-1']])
  expect(host.textContent).toBe('')
})

// Prevents: a failure that only looks like a button that did nothing.
it('says why a session did not continue, and tries again', async () => {
  engine.answer = asking(row('s1', 'Fix the login redirect'))
  engine.onImport = () => Promise.reject(new Error('the disk is full'))
  await show()
  await click('Continue here')
  expect(host.textContent).toContain('The session could not be continued')
  expect(host.querySelector('[role=alert]')?.textContent).toBe(
    'the disk is full',
  )
  engine.onImport = async () => ({ session_id: 'chat-1' })
  await click('Try again')
  expect(opened.mock.calls).toEqual([['chat-1']])
})

// Prevents: "Not now" that answers for one of the sessions shown, or only in
// this browser.
it('puts every session shown aside with "Not now"', async () => {
  engine.answer = asking(row('s1', 'One thing'), row('s2', 'Another thing'))
  await show()
  expect(host.textContent).toContain(
    '2 Claude Code sessions are open in terminals',
  )
  expect(button('Continue “Another thing”')).toBeDefined()
  engine.answer = asking()
  await click('Not now')
  expect(called('claude-code::terminals::set')).toEqual([
    { dismiss: ['s1', 's2'] },
  ])
  expect(host.textContent).toBe('')
})

// Prevents: a way to turn the question off that doesn't say how to get it back.
it('stops asking from its menu, and says where to turn it on', async () => {
  engine.answer = asking(row('s1', 'Fix the login redirect'))
  await show()
  await click('More about this notice')
  engine.answer = { ask: false, sessions: [] }
  await click('Stop asking about new sessions')
  expect(called('claude-code::terminals::set')).toEqual([{ ask: false }])
  expect(host.textContent).toBe(
    'You won’t be asked again. Turn it back on in Settings, under Chat.',
  )
})

// Prevents: errors or an empty box on an engine that can't say, or a question
// whose "Continue here" could only fail.
it('shows nothing without the list, or while Claude Code is not ready', async () => {
  engine.missing = true
  await show()
  expect(host.textContent).toBe('')
  engine.missing = false
  engine.answer = asking(row('s1', 'Fix the login redirect'))
  engine.calls = []
  await act(async () => engineWith('sign_in'))
  expect(host.textContent).toBe('')
  await act(async () => engineWith('ready'))
  expect(host.textContent).toContain('Fix the login redirect')
})

// Prevents: a question answered with the list hidden that opens by itself for
// the next session, and takes the focus from what the person is typing.
it('waits for a click again after "Not now" with the list hidden', async () => {
  engine.answer = asking(row('s1', 'Fix the login redirect'))
  await act(async () => {
    root.render(
      <TooltipProvider>
        <TerminalSessionsButton side="right" onOpened={opened} />
      </TooltipProvider>,
    )
  })
  await click('Claude Code is open in a terminal')
  engine.answer = asking()
  await click('Not now')
  engine.answer = asking(row('s2', 'Another thing'))
  await act(async () => engine.changed?.())
  expect(button('Claude Code is open in a terminal')).toBeDefined()
  expect(document.body.textContent).not.toContain('Another thing')
})
