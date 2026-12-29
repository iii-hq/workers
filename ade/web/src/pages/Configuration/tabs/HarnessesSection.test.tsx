// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { setHarnessCatalogForTests } from '@/lib/harnesses'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

interface Held {
  resolve: (value: unknown) => void
  reject: (reason: unknown) => void
}
// The engine: the harness catalogue, acp-client's agent rows (or a failure
// when `agents` is null), and `sign_out`, answered by `signOut` or held. A
// function named in `hold` waits in `parked` for the test.
const engine = vi.hoisted(() => ({
  calls: [] as [string, unknown][],
  agents: null as unknown[] | null,
  signOut: null as ((payload: unknown) => unknown) | null,
  held: [] as Held[],
  hold: new Set<string>(),
  parked: [] as [string, Held][],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (fn: string, payload?: unknown) => {
      engine.calls.push([fn, payload])
      if (engine.hold.has(fn))
        return new Promise((resolve, reject) => {
          engine.parked.push([fn, { resolve, reject }])
        })
      if (fn === 'harness::harnesses::list') return { harnesses: HARNESSES }
      if (fn === 'acp-client::agents::list') {
        if (!engine.agents) throw new Error('no acp-client')
        return { agents: engine.agents }
      }
      if (fn === 'acp-client::sign_out') {
        if (engine.signOut) return engine.signOut(payload)
        return new Promise((resolve, reject) => {
          engine.held.push({ resolve, reject })
        })
      }
      throw new Error(`no ${fn} in tests`)
    },
  }),
}))

// The dialog has its own tests: here only who it opens for, its end and its close.
vi.mock('@/components/chat/AcpSignInDialog', () => ({
  AcpSignInDialog: ({
    target,
    open,
    onOpenChange,
    onEnded,
  }: {
    target: { agent: string; name: string } | null
    open: boolean
    onOpenChange: (open: boolean) => void
    onEnded: (done: boolean) => void
  }) =>
    target ? (
      <div data-sign-in-dialog={target.agent} data-open={String(open)}>
        {target.name}
        <button type="button" onClick={() => onEnded(true)}>
          ended
        </button>
        <button type="button" onClick={() => onEnded(false)}>
          failed
        </button>
        <button type="button" onClick={() => onOpenChange(false)}>
          close
        </button>
      </div>
    ) : null,
}))

import { HarnessesSection } from './HarnessesSection'

const HARNESSES = [
  {
    id: 'iii',
    name: 'iii',
    description: 'Built in',
    worker: 'harness',
    state: 'ready',
    capabilities: { model: true },
  },
  {
    id: 'acp-codex',
    name: 'Codex',
    description: 'OpenAI’s agent',
    worker: 'acp-client',
    state: 'sign_in',
    detail: 'Run codex login on this computer',
  },
  {
    id: 'acp-opencode',
    name: 'OpenCode',
    description: 'The open agent',
    worker: 'acp-client',
    state: 'ready',
  },
  {
    id: 'acp-gemini',
    name: 'Gemini',
    description: 'Google’s agent',
    worker: 'acp-client',
    state: 'sign_in',
    detail: 'Run gemini on this computer',
  },
]

const AGENTS = [
  {
    agent: 'codex',
    harness: 'acp-codex',
    name: 'Codex',
    state: 'sign_in',
    can_sign_in: true,
    can_sign_out: false,
  },
  {
    agent: 'opencode',
    harness: 'acp-opencode',
    name: 'OpenCode',
    state: 'ready',
    can_sign_in: false,
    can_sign_out: true,
  },
  // An older acp-client: neither flag.
  { agent: 'gemini', harness: 'acp-gemini', name: 'Gemini', state: 'sign_in' },
]

let root: Root | null = null
let host: HTMLElement | null = null

async function flush() {
  await act(async () => {
    for (let i = 0; i < 10; i++) await Promise.resolve()
  })
}

async function render(caps: { agentSignIn: boolean; agentRegistry?: boolean }) {
  setChatCapabilitiesForTests({ harnesses: true, ...caps })
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => {
    root?.render(
      <TooltipProvider delay={0}>
        <HarnessesSection />
      </TooltipProvider>,
    )
  })
  await flush()
}

const row = (harness: string) =>
  document.querySelector(
    `[data-harness-setting="${harness}"]`,
  ) as HTMLElement | null
const button = (scope: ParentNode | null, label: string) =>
  [...(scope?.querySelectorAll('button') ?? [])].find(
    (b) => b.textContent === label,
  ) as HTMLButtonElement | undefined
const labelled = (label: string) =>
  document.querySelector(`[aria-label="${label}"]`) as HTMLButtonElement | null
const confirmDialog = () =>
  document.querySelector('[role="alertdialog"]') as HTMLElement | null
const count = (fn: string) => engine.calls.filter(([f]) => f === fn).length

beforeEach(() => {
  engine.calls.length = 0
  engine.agents = AGENTS
  engine.signOut = null
  engine.held.length = 0
  engine.hold.clear()
  engine.parked.length = 0
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
})

describe('Settings › Harnesses: signing in to an ACP agent and out of it', () => {
  it('has the agents of the registry only with a worker that installs them', async () => {
    const section = () => document.body.textContent?.includes('Add an agent')
    await render({ agentSignIn: true })
    expect(section()).toBe(false)
    expect(count('acp-client::registry::installed')).toBe(0)
    act(() => root?.unmount())
    await render({ agentSignIn: true, agentRegistry: true })
    expect(section()).toBe(true)
  })

  it('shows no buttons and reads no agents without the capability', async () => {
    await render({ agentSignIn: false })
    expect(row('acp-codex')?.textContent).toContain('Codex')
    expect(count('acp-client::agents::list')).toBe(0)
    expect(document.querySelector('[aria-label^="Sign in to"]')).toBeNull()
    expect(document.querySelector('[aria-label^="Sign out of"]')).toBeNull()
    expect(row('acp-codex')?.textContent).toContain(
      'Run codex login on this computer',
    )
  })

  it('gives each row the buttons its flags allow', async () => {
    await render({ agentSignIn: true })
    expect(count('acp-client::agents::list')).toBe(1)

    const codex = row('acp-codex')
    const signIn = codex?.querySelector('[aria-label="Sign in to Codex"]')
    expect(signIn?.textContent).toBe('Sign in')
    expect(codex?.textContent).toContain('Signed out')
    expect(codex?.textContent).toContain('OpenAI’s agent')
    expect(codex?.textContent).not.toContain('Run codex login')
    expect(codex?.querySelector('[aria-label^="Sign out"]')).toBeNull()

    const opencode = row('acp-opencode')
    expect(
      opencode?.querySelector('[aria-label="Sign out of OpenCode"]')
        ?.textContent,
    ).toBe('Sign out')
    expect(opencode?.querySelector('[aria-label^="Sign in"]')).toBeNull()

    // A row without the flags keeps today's text and no button.
    const gemini = row('acp-gemini')
    expect(gemini?.querySelector('button')).toBeNull()
    expect(gemini?.textContent).toContain('Run gemini on this computer')
    expect(gemini?.textContent).not.toContain('Signed out')

    expect(button(row('iii'), 'Providers')).toBeDefined()
  })

  it('opens the dialog for that agent, and reads both lists again once it ended', async () => {
    await render({ agentSignIn: true })
    expect(document.querySelector('[data-sign-in-dialog]')).toBeNull()
    act(() => labelled('Sign in to Codex')?.click())
    const dialog = document.querySelector('[data-sign-in-dialog="codex"]')
    expect(dialog?.textContent).toContain('Codex')

    const lists = count('acp-client::agents::list')
    const catalogs = count('harness::harnesses::list')
    act(() => button(dialog, 'ended')?.click())
    await flush()
    expect(count('acp-client::agents::list')).toBe(lists + 1)
    expect(count('harness::harnesses::list')).toBe(catalogs + 1)
  })

  it('after an end that is not done, reads the row again once the probe after it is over', async () => {
    await render({ agentSignIn: true })
    act(() => labelled('Sign in to Codex')?.click())
    const dialog = () => document.querySelector('[data-sign-in-dialog]')
    act(() => button(dialog(), 'ended')?.click())
    await flush()
    expect(count('acp-client::agents::probe')).toBe(0)

    engine.hold.add('acp-client::agents::probe')
    const lists = count('acp-client::agents::list')
    act(() => button(dialog(), 'failed')?.click())
    await flush()
    expect(count('acp-client::agents::list')).toBe(lists + 1)
    expect(
      engine.calls.find(([f]) => f === 'acp-client::agents::probe')?.[1],
    ).toEqual({ agent: 'codex' })
    // The command signed in before it failed: the worker's probe finds it.
    engine.agents = [
      { ...AGENTS[0], state: 'ready', can_sign_in: false, can_sign_out: true },
      ...AGENTS.slice(1),
    ]
    await act(async () => engine.parked[0]?.[1].resolve(AGENTS[0]))
    await flush()
    expect(count('acp-client::agents::list')).toBe(lists + 2)
    expect(labelled('Sign out of Codex')).toBeInstanceOf(HTMLButtonElement)

    // A failed probe call changes nothing.
    act(() => button(dialog(), 'failed')?.click())
    await flush()
    await act(async () => engine.parked[1]?.[1].reject(new Error('timeout')))
    await flush()
    expect(count('acp-client::agents::list')).toBe(lists + 3)
  })

  it('keeps a closed dialog reading, and opens it again on Sign in', async () => {
    await render({ agentSignIn: true })
    act(() => labelled('Sign in to Codex')?.click())
    const dialog = () => document.querySelector('[data-sign-in-dialog="codex"]')
    act(() => button(dialog(), 'close')?.click())
    // Still there, hidden: the sign-in may end with the window closed.
    expect(dialog()?.getAttribute('data-open')).toBe('false')
    act(() => labelled('Sign in to Codex')?.click())
    expect(dialog()?.getAttribute('data-open')).toBe('true')
  })

  it('reads on for each agent when another one is signed in meanwhile', async () => {
    engine.agents = [
      AGENTS[0],
      { ...AGENTS[1], can_sign_in: true, can_sign_out: false },
    ]
    await render({ agentSignIn: true })
    act(() => labelled('Sign in to Codex')?.click())
    act(() => button(document, 'close')?.click())
    act(() => labelled('Sign in to OpenCode')?.click())
    const dialogs = [...document.querySelectorAll('[data-sign-in-dialog]')]
    expect(
      dialogs.map((d) => [
        d.getAttribute('data-sign-in-dialog'),
        d.getAttribute('data-open'),
      ]),
    ).toEqual([
      ['codex', 'false'],
      ['opencode', 'true'],
    ])
  })

  it('keeps the dialog while acp-client restarts', async () => {
    await render({ agentSignIn: true })
    act(() => labelled('Sign in to Codex')?.click())
    act(() => setChatCapabilitiesForTests({ harnesses: true }))
    expect(
      document.querySelector('[data-sign-in-dialog="codex"]'),
    ).not.toBeNull()
  })

  it('keeps the last rows when a read fails', async () => {
    await render({ agentSignIn: true })
    engine.agents = null
    act(() => labelled('Sign in to Codex')?.click())
    act(() =>
      button(document.querySelector('[data-sign-in-dialog]'), 'ended')?.click(),
    )
    await flush()
    expect(
      row('acp-codex')?.querySelector('[aria-label="Sign in to Codex"]'),
    ).toBeInstanceOf(HTMLButtonElement)
    expect(document.querySelector('[role="alert"]')).toBeNull()
  })

  it('asks before signing out, and does nothing on Cancel', async () => {
    await render({ agentSignIn: true })
    const signOut = () =>
      row('acp-opencode')?.querySelector(
        '[aria-label*="out of OpenCode"]',
      ) as HTMLButtonElement
    act(() => signOut().click())
    expect(confirmDialog()?.textContent).toContain('Sign out of OpenCode?')
    expect(confirmDialog()?.textContent).toContain(
      'This signs OpenCode out on this computer, also outside iii. Its chats need a new sign-in at their next message.',
    )
    act(() => button(confirmDialog(), 'Cancel')?.click())
    await flush()
    expect(count('acp-client::sign_out')).toBe(0)

    act(() => signOut().click())
    act(() => button(confirmDialog(), 'Sign out')?.click())
    await flush()
    expect(engine.calls).toContainEqual([
      'acp-client::sign_out',
      { agent: 'opencode' },
    ])
    // Focusable while it runs, so the focus the question gives back stays.
    expect(signOut().disabled).toBe(false)
    expect(signOut().getAttribute('aria-disabled')).toBe('true')
    expect(signOut().textContent).toBe('Signing out…')
    expect(signOut().getAttribute('aria-label')).toBe(
      'Signing out of OpenCode…',
    )

    const lists = count('acp-client::agents::list')
    const catalogs = count('harness::harnesses::list')
    engine.agents = [
      {
        ...AGENTS[1],
        state: 'sign_in',
        can_sign_in: true,
        can_sign_out: false,
      },
    ]
    await act(async () => {
      engine.held[0]?.resolve(engine.agents?.[0])
    })
    await flush()
    expect(count('acp-client::agents::list')).toBe(lists + 1)
    expect(count('harness::harnesses::list')).toBe(catalogs + 1)
    expect(
      row('acp-opencode')?.querySelector('[aria-label="Sign in to OpenCode"]'),
    ).toBeInstanceOf(HTMLButtonElement)
    // The catalogue still says ready: the colour follows the agent's row.
    expect(row('acp-opencode')?.querySelector('.text-warn')?.textContent).toBe(
      'Signed out',
    )
  })

  it('says of a key iii keeps what a sign-out does, and what stays after it', async () => {
    const kept = { ...AGENTS[1], kept_key: true }
    const out = {
      ...kept,
      state: 'sign_in',
      can_sign_in: true,
      can_sign_out: false,
    }
    const page = 'https://example.com/dashboard/api-keys'
    engine.agents = [kept]
    engine.signOut = () => {
      engine.agents = [out]
      return {
        ...out,
        note: `The key stays valid at its maker, or until you delete it on ${page}.`,
      }
    }
    await render({ agentSignIn: true })
    act(() => labelled('Sign out of OpenCode')?.click())
    expect(confirmDialog()?.textContent).toContain(
      'iii deletes its key for OpenCode. Its chats need a new sign-in at their next message.',
    )
    expect(confirmDialog()?.textContent).not.toContain('outside iii')
    act(() => button(confirmDialog(), 'Sign out')?.click())
    await flush()
    const note = () => row('acp-opencode')?.querySelector('[role="status"]')
    expect(note()?.textContent).toBe(
      `The key stays valid at its maker, or until you delete it on ${page}.`,
    )
    expect(note()?.querySelector('a')?.href).toBe(page)

    // A new sign-in ends it, also one in another window.
    engine.agents = [kept]
    act(() => labelled('Sign in to OpenCode')?.click())
    act(() =>
      button(
        document.querySelector('[data-sign-in-dialog]'),
        'failed',
      )?.click(),
    )
    await flush()
    expect(note()).toBeNull()
  })

  it('shows why the maker of a kept key refused it, beside Sign in', async () => {
    engine.agents = [{ ...AGENTS[0], kept_key: true, why: 'Invalid API key.' }]
    await render({ agentSignIn: true })
    expect(row('acp-codex')?.textContent).toContain('Invalid API key.')
    // How to sign in is what the button is for.
    expect(row('acp-codex')?.textContent).not.toContain('Run codex login')
    expect(labelled('Sign in to Codex')).not.toBeNull()
  })

  it('reads the catalogue again after a sign-in ended, not the read in flight', async () => {
    await render({ agentSignIn: true })
    engine.hold.add('harness::harnesses::list')
    act(() => labelled('Sign in to Codex')?.click())
    const ended = () =>
      act(() =>
        button(
          document.querySelector('[data-sign-in-dialog]'),
          'ended',
        )?.click(),
      )
    ended()
    await flush()
    const catalogs = count('harness::harnesses::list')
    // Started before the second end: its answer may be older.
    ended()
    await flush()
    expect(count('harness::harnesses::list')).toBe(catalogs)
    engine.parked[0]?.[1].resolve({ harnesses: HARNESSES })
    await flush()
    expect(count('harness::harnesses::list')).toBe(catalogs + 1)
    engine.parked[1]?.[1].resolve({ harnesses: HARNESSES })
    await flush()
  })

  it('shows the row a sign-out answers at once, and an older read does not undo it', async () => {
    await render({ agentSignIn: true })
    engine.hold.add('acp-client::agents::list')
    act(() => labelled('Sign out of OpenCode')?.click())
    act(() => button(confirmDialog(), 'Sign out')?.click())
    await flush()
    // A read from before the sign-out ended.
    act(() => labelled('Sign in to Codex')?.click())
    act(() =>
      button(document.querySelector('[data-sign-in-dialog]'), 'ended')?.click(),
    )
    await flush()
    await act(async () => {
      engine.held[0]?.resolve({
        ...AGENTS[1],
        state: 'sign_in',
        can_sign_in: true,
        can_sign_out: false,
      })
    })
    await flush()
    const signedOut = () =>
      row('acp-opencode')?.querySelector('[aria-label="Sign in to OpenCode"]')
    expect(signedOut()).toBeInstanceOf(HTMLButtonElement)
    await act(async () => engine.parked[0]?.[1].resolve({ agents: AGENTS }))
    await flush()
    expect(signedOut()).toBeInstanceOf(HTMLButtonElement)
  })

  it('keeps each sign-out running and its failure apart', async () => {
    engine.agents = [
      { ...AGENTS[0], state: 'ready', can_sign_in: false, can_sign_out: true },
      AGENTS[1],
    ]
    await render({ agentSignIn: true })
    const signOut = (name: string) =>
      document.querySelector(
        `[aria-label*="out of ${name}"]`,
      ) as HTMLButtonElement | null
    const running = (name: string) =>
      signOut(name)?.getAttribute('aria-disabled') === 'true'
    for (const name of ['OpenCode', 'Codex']) {
      act(() => signOut(name)?.click())
      act(() => button(confirmDialog(), 'Sign out')?.click())
      await flush()
    }
    expect(running('OpenCode')).toBe(true)
    expect(running('Codex')).toBe(true)

    await act(async () => {
      engine.held[0]?.reject(new Error('OpenCode stayed signed in.'))
    })
    await flush()
    expect(running('OpenCode')).toBe(false)
    expect(running('Codex')).toBe(true)
    expect(signOut('Codex')?.textContent).toBe('Signing out…')

    await act(async () => {
      engine.held[1]?.reject(new Error('Codex stayed signed in.'))
    })
    await flush()
    expect(
      row('acp-opencode')?.querySelector('[role="alert"]')?.textContent,
    ).toBe('OpenCode stayed signed in.')
    expect(row('acp-codex')?.querySelector('[role="alert"]')?.textContent).toBe(
      'Codex stayed signed in.',
    )
  })

  it('shows a refused sign-out’s sentence in the row', async () => {
    engine.signOut = () => {
      throw new Error('A sign-in to OpenCode is running. Cancel it first.')
    }
    await render({ agentSignIn: true })
    act(() => labelled('Sign out of OpenCode')?.click())
    act(() => button(confirmDialog(), 'Sign out')?.click())
    await flush()
    const alert = row('acp-opencode')?.querySelector('[role="alert"]')
    expect(alert?.textContent).toBe(
      'A sign-in to OpenCode is running. Cancel it first.',
    )
    const signOut = row('acp-opencode')?.querySelector(
      '[aria-label="Sign out of OpenCode"]',
    ) as HTMLButtonElement
    expect(signOut.disabled).toBe(false)
    expect(signOut.textContent).toBe('Sign out')

    // Signed out after all: the failure says nothing any more, and a sign-in
    // to OpenCode takes it away for good.
    engine.agents = [
      AGENTS[0],
      { ...AGENTS[1], can_sign_in: true, can_sign_out: false },
    ]
    const signInDone = async (name: string) => {
      act(() => labelled(`Sign in to ${name}`)?.click())
      act(() =>
        button(document.querySelector('[data-open="true"]'), 'ended')?.click(),
      )
      await flush()
    }
    await signInDone('Codex')
    expect(labelled('Sign in to OpenCode')).not.toBeNull()
    expect(row('acp-opencode')?.querySelector('[role="alert"]')).toBeNull()
    engine.agents = AGENTS
    await signInDone('OpenCode')
    expect(labelled('Sign out of OpenCode')).not.toBeNull()
    expect(row('acp-opencode')?.querySelector('[role="alert"]')).toBeNull()
  })
})
