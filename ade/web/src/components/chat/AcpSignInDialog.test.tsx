// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type {
  AcpSignInState,
  AcpTerminalOutput,
} from '@/lib/backend/acp-sign-in'

/* acp-client's sign-in functions, as fakes: no engine, no agent. */
const calls = vi.hoisted(() => ({
  startAcpSignIn: vi.fn(),
  chooseAcpSignIn: vi.fn(),
  acpSignInStatus: vi.fn(),
  cancelAcpSignIn: vi.fn(),
  listAcpAgents: vi.fn(),
}))
vi.mock('@/lib/backend/acp-sign-in', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend/acp-sign-in')>()),
  ...calls,
}))
const engine = vi.hoisted(() => ({
  listener: null as ((state: string) => void) | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    addConnectionStateListener: (listener: (state: string) => void) => {
      engine.listener = listener
      listener('connected')
      return () => {
        engine.listener = null
      }
    },
  }),
}))
const copy = vi.hoisted(() => vi.fn(async () => true))
vi.mock('@/lib/clipboard', () => ({ copyTextToClipboard: copy }))

type TerminalProps = Parameters<typeof import('./AcpSignInTerminal').default>[0]
/* The terminal view as a stub: its props, and a reader the test drives. */
const view = vi.hoisted(() => ({
  props: null as TerminalProps | null,
  mounts: 0,
  offset: 0,
  taken: [] as [AcpTerminalOutput, Parameters<TerminalReader['take']>[1]][],
  /** The reader is given once this settles: a view still loading. */
  gate: Promise.resolve(),
}))
vi.mock('./AcpSignInTerminal', async () => {
  const { useEffect } = await import('react')
  return {
    default: function Stub(props: TerminalProps) {
      view.props = props
      useEffect(() => {
        view.mounts++
        let mounted = true
        void view.gate.then(() => {
          if (mounted)
            props.onReader({
              offset: () => view.offset,
              take: (output, grid) => view.taken.push([output, grid]),
            })
        })
        return () => {
          mounted = false
          props.onReader(null)
        }
      }, [])
      return (
        <div
          data-terminal=""
          data-live={String(props.live)}
          data-first={String(props.first)}
        >
          <textarea aria-label="Terminal input" />
        </div>
      )
    },
  }
})

import { AcpSignInDialog } from './AcpSignInDialog'
import type { TerminalReader } from './AcpSignInTerminal'

const target = { agent: 'codex', name: 'Codex' }

function state(over: Partial<AcpSignInState> = {}): AcpSignInState {
  return {
    id: 's1',
    agent: 'codex',
    state: 'starting',
    version: 1,
    methods: [],
    noDisplay: false,
    otherWays: false,
    url: null,
    message: null,
    code: null,
    cols: null,
    rows: null,
    owner: null,
    output: null,
    ...over,
  }
}

const term = state({
  state: 'terminal',
  version: 2,
  otherWays: true,
  cols: 80,
  rows: 24,
  owner: 'w1',
})
const grid = { cols: 80, rows: 24, owner: 'w1' }
const output = (start: number, text: string): AcpTerminalOutput => ({
  start,
  bytes: new TextEncoder().encode(text),
})

const withLink = state({
  state: 'waiting',
  version: 2,
  otherWays: true,
  url: new URL('https://example.com/device'),
  message: 'Sign in and enter this code: ABCD-EFGH',
  code: 'ABCD-EFGH',
})

/** The status calls in flight, answered by the test. */
type Pending = {
  id: string
  version: number
  offset: number | null
  resolve: (s: AcpSignInState) => void
  reject: (e: unknown) => void
}
let statuses: Pending[] = []
let root: Root | null = null

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  statuses = []
  view.props = null
  view.mounts = 0
  view.offset = 0
  view.taken = []
  view.gate = Promise.resolve()
  calls.startAcpSignIn.mockResolvedValue(state())
  calls.acpSignInStatus.mockImplementation(
    (id: string, version: number, offset: number | null = null) =>
      new Promise((resolve, reject) =>
        statuses.push({ id, version, offset, resolve, reject }),
      ),
  )
  calls.cancelAcpSignIn.mockResolvedValue(state({ state: 'cancelled' }))
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
  for (const fn of Object.values(calls)) fn.mockReset()
  copy.mockClear()
})

async function render(first?: AcpSignInState, Dialog = AcpSignInDialog) {
  if (first) calls.startAcpSignIn.mockResolvedValue(first)
  const onOpenChange = vi.fn()
  const onEnded = vi.fn()
  const show = (t: typeof target, open: boolean) =>
    root?.render(
      <TooltipProvider delay={0}>
        <Dialog
          target={t}
          open={open}
          onOpenChange={onOpenChange}
          onEnded={onEnded}
        />
      </TooltipProvider>,
    )
  root = createRoot(document.body.appendChild(document.createElement('div')))
  let current = { ...target }
  await act(async () => show(current, true))
  return {
    onOpenChange,
    onEnded,
    /** Hidden, still reading, as Settings closes it. */
    close: () => act(async () => show(current, false)),
    /** Shown again with what it shows already. */
    open: () => act(async () => show(current, true)),
    /** A new Sign in click: a new target. */
    reopen: () => {
      current = { ...target }
      return act(async () => show(current, true))
    },
  }
}

const dialog = () =>
  document.body.querySelector('[role="dialog"]') as HTMLElement
const text = () => dialog().textContent ?? ''
const button = (label: string) =>
  [...dialog().querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === label,
  ) as HTMLButtonElement | undefined
const terminal = () =>
  document.body.querySelector<HTMLElement>('[data-terminal]')
const statusLines = () =>
  [...dialog().querySelectorAll('[role="status"]')].map((e) => e.textContent)

/** What a screen reader hears when it changes. */
const announced = () =>
  [...dialog().querySelectorAll('[aria-live], [role="status"]')].map(
    (e) => e.textContent,
  )

/** Answer the newest status call. */
async function answer(next: AcpSignInState) {
  const last = statuses.at(-1)
  await act(async () => last?.resolve(next))
}

describe('signing in to an ACP agent', () => {
  it('says it starts the agent, and asks for the state from there', async () => {
    calls.startAcpSignIn.mockReturnValue(new Promise(() => undefined))
    await render()
    expect(calls.startAcpSignIn).toHaveBeenCalledWith(
      'codex',
      expect.any(String),
    )
    expect(text()).toContain('Sign in to Codex')
    expect(statusLines()).toContain('Starting Codex…')
  })

  it('asks for the state after the one start answered', async () => {
    await render(withLink)
    expect(statuses.map((s) => [s.id, s.version])).toEqual([['s1', 2]])
  })

  it('offers the methods, the first chosen, and sends the chosen one', async () => {
    calls.chooseAcpSignIn.mockResolvedValue(
      state({ state: 'waiting', version: 3 }),
    )
    await render(
      state({
        state: 'choose',
        version: 2,
        methods: [
          { id: 'device', name: 'Device code', description: 'Any device' },
          { id: 'browser', name: 'Browser', description: 'This computer' },
        ],
      }),
    )
    expect(text()).toContain('How do you want to sign in?')
    expect(text()).toContain('Any device')
    const radios = [...dialog().querySelectorAll('[role="radio"]')]
    expect(radios.map((r) => r.getAttribute('aria-checked'))).toEqual([
      'true',
      'false',
    ])
    await act(async () => (radios[1] as HTMLElement).click())
    await act(async () => button('Continue')?.click())
    expect(calls.chooseAcpSignIn).toHaveBeenCalledWith(
      's1',
      'browser',
      calls.startAcpSignIn.mock.calls[0][1],
    )
    expect(text()).toContain('Waiting for Codex…')
    // The dialog takes the focus a frame after it opens.
    await act(() =>
      vi.waitFor(() =>
        expect(dialog().contains(document.activeElement)).toBe(true),
      ),
    )
  })

  it('keeps Continue focusable while it waits, so focus stays in the dialog', async () => {
    calls.chooseAcpSignIn.mockReturnValue(new Promise(() => undefined))
    await render(
      state({
        state: 'choose',
        version: 2,
        methods: [{ id: 'login', name: 'Log in', description: '' }],
      }),
    )
    await act(async () => button('Continue')?.click())
    // A disabled button drops its focus to the page in a real browser.
    expect(button('Continue')?.disabled).toBe(false)
    expect(button('Continue')?.getAttribute('aria-disabled')).toBe('true')
  })

  it('says why the choice failed, and lets the person choose again', async () => {
    calls.chooseAcpSignIn.mockRejectedValue(new Error('The method is gone.'))
    await render(
      state({
        state: 'choose',
        version: 2,
        methods: [{ id: 'login', name: 'Log in', description: '' }],
      }),
    )
    await act(async () => button('Continue')?.click())
    expect(dialog().querySelector('[role="alert"]')?.textContent).toBe(
      'The method is gone.',
    )
    expect(text()).toContain('How do you want to sign in?')
    expect(button('Continue')?.getAttribute('aria-disabled')).not.toBe('true')
  })

  it('never shows a choice of one method', async () => {
    calls.chooseAcpSignIn.mockResolvedValue(
      state({ state: 'waiting', version: 3 }),
    )
    await render(
      state({
        state: 'choose',
        version: 2,
        methods: [{ id: 'login', name: 'Log in', description: 'With a link' }],
      }),
    )
    expect(dialog().querySelector('[role="radio"]')).toBeNull()
    await act(async () => button('Continue')?.click())
    expect(calls.chooseAcpSignIn).toHaveBeenCalledWith(
      's1',
      'login',
      expect.any(String),
    )
  })

  it('shows the link and its code, and opens nothing by itself', async () => {
    const open = vi.fn()
    vi.stubGlobal('open', open)
    await render(withLink)
    expect(text()).toContain('Sign in and enter this code: ABCD-EFGH')
    const link = dialog().querySelector('a') as HTMLAnchorElement
    expect(link.getAttribute('href')).toBe('https://example.com/device')
    expect(link.getAttribute('target')).toBe('_blank')
    expect(link.getAttribute('rel')).toBe('noopener noreferrer')
    expect(link.textContent).toBe('Open example.com ↗')
    expect(statusLines()).toContain('Waiting for you to finish there…')
    expect(text()).toContain('You can close this window: the sign-in goes on.')
    expect(button('Try another way')).toBeDefined()
    await act(async () => button('Copy')?.click())
    expect(copy).toHaveBeenCalledWith('ABCD-EFGH')
    expect(button('Copied')).toBeDefined()
    await act(async () => button('Copy link')?.click())
    expect(copy).toHaveBeenCalledWith('https://example.com/device')
    expect(button('Link copied')).toBeDefined()
    expect(open).not.toHaveBeenCalled()
  })

  it('says Copy again once the agent sends a new code and link', async () => {
    await render(withLink)
    await act(async () => button('Copy')?.click())
    await act(async () => button('Copy link')?.click())
    await answer({
      ...withLink,
      version: 3,
      url: new URL('https://example.com/other'),
      code: 'WXYZ-1234',
    })
    expect(button('Copied')).toBeUndefined()
    expect(button('Copy')).toBeDefined()
    expect(button('Link copied')).toBeUndefined()
    expect(button('Copy link')).toBeDefined()
  })

  it('says where a browser page opens while no link came', async () => {
    await render(state({ state: 'waiting', version: 2 }))
    expect(statusLines()).toContain(
      'Waiting for Codex… If a browser page is needed, it opens on the computer that runs iii.',
    )
    expect(button('Try another way')).toBeUndefined()
    await answer(state({ state: 'waiting', version: 3, noDisplay: true }))
    expect(statusLines()).toContain(
      'Waiting for Codex… The computer that runs iii has no display, so a browser page cannot open there.',
    )
  })

  it('checks, then ends signed in and says so once', async () => {
    const { onEnded, onOpenChange } = await render(
      state({ state: 'checking', version: 4 }),
    )
    expect(statusLines()).toContain('Checking that Codex works…')
    await answer(state({ state: 'done', version: 5 }))
    expect(text()).toContain('Codex is signed in')
    expect(announced()).toContain('Codex is signed in')
    expect(onEnded).toHaveBeenCalledTimes(1)
    expect(onEnded).toHaveBeenCalledWith(true)
    expect(statuses).toHaveLength(1)
    act(() => button('Done')?.click())
    expect(onOpenChange).toHaveBeenCalledWith(false)
    expect(onEnded).toHaveBeenCalledTimes(1)
  })

  it('in the check, Close only closes: it is too late to cancel', async () => {
    const { onOpenChange } = await render(
      state({ state: 'checking', version: 4 }),
    )
    expect(button('Cancel')).toBeUndefined()
    act(() => button('Close')?.click())
    expect(onOpenChange).toHaveBeenCalledWith(false)
    expect(calls.cancelAcpSignIn).not.toHaveBeenCalled()
  })

  it('says why it failed, and tries again', async () => {
    const { onEnded } = await render(withLink)
    await answer(
      state({
        state: 'failed',
        version: 3,
        message: 'The agent still asks for a sign-in.',
      }),
    )
    expect(text()).toContain('Codex could not sign in')
    expect(dialog().querySelector('[role="alert"]')?.textContent).toBe(
      'The agent still asks for a sign-in.',
    )
    // The check that failed changed the agent's row too.
    expect(onEnded).toHaveBeenCalledTimes(1)
    expect(onEnded).toHaveBeenCalledWith(false)
    calls.startAcpSignIn.mockResolvedValue(state({ id: 's2' }))
    await act(async () => button('Try again')?.click())
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(2)
    expect(statuses.at(-1)?.id).toBe('s2')
  })

  it('says it was cancelled elsewhere, with Try again', async () => {
    const { onEnded } = await render(withLink)
    await answer(state({ state: 'cancelled', version: 3 }))
    expect(onEnded).toHaveBeenCalledTimes(1)
    expect(text()).toContain('This sign-in was cancelled')
    expect(announced()).toContain('This sign-in was cancelled')
    expect(button('Try again')).toBeDefined()
  })

  it('ignores an answer older than what it shows', async () => {
    await render(withLink)
    await answer(state({ state: 'checking', version: 1 }))
    expect(text()).toContain('Waiting for you to finish there…')
    expect(statuses.at(-1)?.version).toBe(2)
  })

  it('asks again a second after a failed call, and keeps what it shows', async () => {
    vi.useFakeTimers()
    await render(withLink)
    await act(async () => statuses[0]?.reject(new Error('timeout')))
    expect(text()).toContain('Waiting for you to finish there…')
    await act(async () => vi.advanceTimersByTimeAsync(999))
    expect(statuses).toHaveLength(1)
    await act(async () => vi.advanceTimersByTimeAsync(1))
    expect(statuses).toHaveLength(2)
  })

  it('asks again at once on a return to the page, and drops the late answer', async () => {
    await render(state({ state: 'waiting', version: 2 }))
    await act(async () => document.dispatchEvent(new Event('visibilitychange')))
    expect(statuses).toHaveLength(2)
    await act(async () => statuses[1]?.resolve({ ...withLink, version: 3 }))
    await act(async () =>
      statuses[0]?.resolve(state({ state: 'failed', version: 4 })),
    )
    expect(text()).toContain('Waiting for you to finish there…')
    expect(statuses.at(-1)?.version).toBe(3)
  })

  it('asks again at once when the connection comes back', async () => {
    await render(state({ state: 'waiting', version: 2 }))
    expect(statuses).toHaveLength(1)
    await act(async () => engine.listener?.('reconnecting'))
    await act(async () => engine.listener?.('connected'))
    expect(statuses).toHaveLength(2)
  })

  it('reads the row of a sign-in that is over: signed in', async () => {
    calls.listAcpAgents.mockResolvedValue([
      { agent: 'codex', harness: 'acp-codex', name: 'Codex', state: 'ready' },
    ])
    const { onEnded } = await render(withLink)
    await act(async () =>
      statuses[0]?.reject(new Error('This sign-in is over. Start a new one.')),
    )
    expect(text()).toContain('Codex is signed in')
    expect(onEnded).toHaveBeenCalledTimes(1)
    expect(onEnded).toHaveBeenCalledWith(true)
  })

  it('reads the row of a sign-in that is over: not signed in', async () => {
    calls.listAcpAgents.mockResolvedValue([
      { agent: 'codex', harness: 'acp-codex', name: 'Codex', state: 'sign_in' },
    ])
    const { onEnded } = await render(withLink)
    await act(async () =>
      statuses[0]?.reject(new Error('This sign-in is over. Start a new one.')),
    )
    expect(text()).toContain('This sign-in is over.')
    expect(onEnded).toHaveBeenCalledTimes(1)
    expect(onEnded).toHaveBeenCalledWith(false)
    expect(text()).not.toContain('Start a new one')
    expect(button('Try again')).toBeDefined()
  })

  it('goes on when closed, so the row turns ready, and ends on Cancel', async () => {
    const first = await render(withLink)
    await first.close()
    expect(calls.cancelAcpSignIn).not.toHaveBeenCalled()
    expect(document.body.querySelector('[role="dialog"]')).toBeNull()
    // Finished on the phone while the window is closed.
    await answer(state({ state: 'checking', version: 3 }))
    await answer(state({ state: 'done', version: 4 }))
    expect(first.onEnded).toHaveBeenCalledTimes(1)
    act(() => root?.unmount())
    statuses = []
    const second = await render(withLink)
    await act(async () => button('Cancel')?.click())
    expect(calls.cancelAcpSignIn).toHaveBeenCalledWith('s1')
    expect(second.onOpenChange).toHaveBeenCalledWith(false)
  })

  it('starts again only once the cancel ended the old one', async () => {
    let cancelled: (s: AcpSignInState) => void = () => undefined
    calls.cancelAcpSignIn.mockReturnValue(
      new Promise((resolve) => {
        cancelled = resolve
      }),
    )
    const { close, reopen } = await render(withLink)
    await act(async () => button('Cancel')?.click())
    await close()
    await reopen()
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(1)
    await act(async () => cancelled(state({ state: 'cancelled', version: 3 })))
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(2)
  })

  it('shows what start answers when the same dialog opens again', async () => {
    const { close, reopen } = await render(withLink)
    await act(async () => button('Copy')?.click())
    await close()
    calls.startAcpSignIn.mockResolvedValue(
      state({ state: 'waiting', version: 5 }),
    )
    await reopen()
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(2)
    expect(statusLines()).toContain(
      'Waiting for Codex… If a browser page is needed, it opens on the computer that runs iii.',
    )
    expect(text()).not.toContain('ABCD-EFGH')
    // Newer than what shows: only the end of its loop drops it.
    await act(async () => statuses[0]?.resolve({ ...withLink, version: 6 }))
    expect(text()).not.toContain('ABCD-EFGH')
    expect(statuses.at(-1)?.version).toBe(5)
  })

  it('drops a start answered after a newer opening', async () => {
    let late: (s: AcpSignInState) => void = () => undefined
    calls.startAcpSignIn.mockReturnValueOnce(
      new Promise((resolve) => {
        late = resolve
      }),
    )
    const { reopen } = await render()
    calls.startAcpSignIn.mockResolvedValue(
      state({ state: 'waiting', version: 5 }),
    )
    await reopen()
    await act(async () => late({ ...withLink, version: 6 }))
    expect(text()).not.toContain('ABCD-EFGH')
    expect(statuses.map((s) => s.version)).toEqual([5])
  })

  it('says why it could not start, with Try again', async () => {
    calls.startAcpSignIn.mockRejectedValue(new Error('Codex is not installed.'))
    await render()
    expect(text()).toContain('Codex could not sign in')
    expect(dialog().querySelector('[role="alert"]')?.textContent).toBe(
      'Codex is not installed.',
    )
    expect(statuses).toHaveLength(0)
    calls.startAcpSignIn.mockResolvedValue(withLink)
    await act(async () => button('Try again')?.click())
    expect(text()).toContain('ABCD-EFGH')
  })

  it('cancels before it starts another way', async () => {
    let cancelled: (s: AcpSignInState) => void = () => undefined
    calls.cancelAcpSignIn.mockReturnValue(
      new Promise((resolve) => {
        cancelled = resolve
      }),
    )
    await render(withLink)
    await act(async () => button('Try another way')?.click())
    expect(calls.cancelAcpSignIn).toHaveBeenCalledWith('s1')
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(1)
    await act(async () => cancelled(state({ state: 'cancelled', version: 3 })))
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(2)
  })

  it('shows how it ended when the cancel for another way finds it over', async () => {
    calls.cancelAcpSignIn.mockResolvedValue(
      state({ state: 'done', version: 4 }),
    )
    const { onEnded } = await render(withLink)
    await act(async () => button('Try another way')?.click())
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(1)
    expect(text()).toContain('Codex is signed in')
    expect(onEnded).toHaveBeenCalledTimes(1)
  })

  it('starts another way also when its cancel fails', async () => {
    calls.cancelAcpSignIn.mockRejectedValue(new Error('timeout'))
    await render(withLink)
    await act(async () => button('Try another way')?.click())
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(2)
  })

  it('reads on to the end when the cancel for another way fails after Cancel', async () => {
    let failed: (e: unknown) => void = () => undefined
    calls.cancelAcpSignIn
      .mockReturnValueOnce(
        new Promise((_, reject) => {
          failed = reject
        }),
      )
      .mockReturnValueOnce(new Promise(() => undefined))
    const { onEnded } = await render(withLink)
    await act(async () => button('Try another way')?.click())
    await act(async () => button('Cancel')?.click())
    await act(async () => failed(new Error('timeout')))
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(1)
    await act(async () =>
      statuses.at(-1)?.resolve(state({ state: 'done', version: 4 })),
    )
    expect(onEnded).toHaveBeenCalledTimes(1)
  })

  it('starts no other way once Cancel was pressed, but goes on after the X', async () => {
    const pending: ((s: AcpSignInState) => void)[] = []
    calls.cancelAcpSignIn.mockImplementation(
      () => new Promise((resolve) => pending.push(resolve)),
    )
    const first = await render(withLink)
    await act(async () => button('Try another way')?.click())
    await act(async () => button('Cancel')?.click())
    expect(first.onOpenChange).toHaveBeenCalledWith(false)
    const ended = state({ state: 'cancelled', version: 3 })
    await act(async () => {
      for (const resolve of pending) resolve(ended)
    })
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(1)
    expect(first.onEnded).toHaveBeenCalledTimes(1)

    act(() => root?.unmount())
    pending.length = 0
    await render(withLink)
    await act(async () => button('Try another way')?.click())
    const x = dialog().querySelector(
      '[data-slot="dialog-close"]',
    ) as HTMLButtonElement
    await act(async () => x.click())
    await act(async () => pending[0]?.(ended))
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(3)
  })
  it('the_terminal_gets_its_output', async () => {
    view.offset = 5
    await render(term)
    expect(text()).toContain(
      "Finish the sign-in in Codex's own command below. It can close by itself once Codex is signed in. If it stays open after that, quit the command.",
    )
    expect(text()).toContain('You can close this window: the sign-in goes on.')
    // Asked before the view loaded, then again at once with its position.
    expect(statuses.map((s) => [s.version, s.offset])).toEqual([
      [2, null],
      [2, 5],
    ])
    // Output does not move the version: the answer is not newer, yet read.
    await answer({ ...term, output: output(5, 'menu') })
    expect(view.taken).toEqual([[output(5, 'menu'), grid]])
    expect(view.props?.owner).toBe('w1')
    expect(statuses.at(-1)).toMatchObject({ version: 2, offset: 5 })
  })

  it('a_closed_window_reads_no_output', async () => {
    const { close } = await render(term)
    await close()
    expect(terminal()).toBeNull()
    await answer({ ...term, output: output(0, 'menu') })
    expect(view.taken).toEqual([])
    expect(statuses.at(-1)?.offset).toBeNull()
  })

  it('a_view_that_loads_after_the_end_still_reads', async () => {
    vi.useFakeTimers()
    let load = () => {}
    view.gate = new Promise((resolve) => {
      load = resolve
    })
    const failed = state({
      state: 'failed',
      version: 3,
      cols: 80,
      rows: 24,
      message: 'The sign-in command ended with code 1.',
    })
    await render(term)
    await answer(failed)
    expect(statuses).toHaveLength(1)
    await act(async () => load())
    expect(statuses.at(-1)).toMatchObject({ id: 's1', version: 0, offset: 0 })
    await act(async () => statuses.at(-1)?.reject(new Error('timeout')))
    await act(async () => vi.advanceTimersByTimeAsync(1_000))
    expect(statuses).toHaveLength(3)
    await act(async () =>
      statuses.at(-1)?.resolve({ ...failed, output: output(0, 'bye') }),
    )
    expect(view.taken).toEqual([[output(0, 'bye'), { ...grid, owner: null }]])
    expect(text()).toContain('The sign-in command ended with code 1.')
  })

  it('keeps the terminal when the command failed, with the reason and Try again', async () => {
    await render(term)
    expect(terminal()?.dataset.live).toBe('true')
    await answer(
      state({
        state: 'failed',
        version: 3,
        cols: 80,
        rows: 24,
        message: 'The sign-in command ended with code 1.',
      }),
    )
    expect(terminal()?.dataset.live).toBe('false')
    expect(view.mounts).toBe(1)
    expect(dialog().querySelector('[role="alert"]')?.textContent).toBe(
      'The sign-in command ended with code 1.',
    )
    expect(button('Try again')).toBeDefined()
  })

  it('keeps the terminal in the check, and drops it when done', async () => {
    await render(term)
    await answer(state({ state: 'checking', version: 3, cols: 80, rows: 24 }))
    expect(terminal()?.dataset.live).toBe('false')
    expect(view.mounts).toBe(1)
    expect(statusLines()).toContain('Checking that Codex works…')
    expect(button('Close')).toBeDefined()
    expect(button('Cancel')).toBeUndefined()
    await answer(state({ state: 'done', version: 4, cols: 80, rows: 24 }))
    expect(terminal()).toBeNull()
    expect(text()).toContain('Codex is signed in')
  })

  it('a new sign-in gets a terminal of its own', async () => {
    await render(term)
    await answer(state({ state: 'failed', version: 3, cols: 80, rows: 24 }))
    calls.startAcpSignIn.mockResolvedValue({ ...term, id: 's2' })
    await act(async () => button('Try again')?.click())
    expect(view.props?.id).toBe('s2')
    expect(view.mounts).toBe(2)
  })

  it('a first answer of terminal gives first: false', async () => {
    await render(term)
    expect(terminal()?.dataset.first).toBe('false')
  })

  it('a window that saw the sign-in begin gives first: true', async () => {
    await render()
    await answer({ ...term, version: 3 })
    expect(terminal()?.dataset.first).toBe('true')
    // Else the worker's owner is no window, and the program gets no answer.
    expect(view.props?.me).toBe(calls.startAcpSignIn.mock.calls[0][1])
  })

  it('opened again on Sign in, the same window no longer counts as the first', async () => {
    const { reopen } = await render()
    await answer({ ...term, version: 3 })
    calls.startAcpSignIn.mockResolvedValue({ ...term, version: 3 })
    await reopen()
    expect(terminal()?.dataset.first).toBe('false')
  })

  it('F6 moves the focus to Cancel, to Close in the check, and to Try again after the end', async () => {
    await render(term)
    await act(async () => view.props?.onLeave())
    expect(document.activeElement?.textContent).toBe('Cancel')
    await answer(state({ state: 'checking', version: 3, cols: 80, rows: 24 }))
    await act(async () => view.props?.onLeave())
    expect(document.activeElement?.textContent).toBe('Close')
    await answer(state({ state: 'failed', version: 4, cols: 80, rows: 24 }))
    await act(async () => view.props?.onLeave())
    expect(document.activeElement?.textContent).toBe('Try again')
  })

  it('opened again with a terminal, the focus is not in it', async () => {
    const { close, open } = await render(term)
    await close()
    await open()
    await act(async () => new Promise((resolve) => setTimeout(resolve, 50)))
    expect(terminal()).not.toBeNull()
    expect(terminal()?.contains(document.activeElement)).toBe(false)
    expect(document.activeElement?.textContent).toBe('Cancel')
  })

  it('cancels before it starts another way from the terminal', async () => {
    let cancelled: (s: AcpSignInState) => void = () => undefined
    calls.cancelAcpSignIn.mockReturnValue(
      new Promise((resolve) => {
        cancelled = resolve
      }),
    )
    await render(term)
    await act(async () => button('Try another way')?.click())
    expect(calls.cancelAcpSignIn).toHaveBeenCalledWith('s1')
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(1)
    await act(async () => cancelled(state({ state: 'cancelled', version: 3 })))
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(2)
  })

  it('reads the last output when the cancel for another way finds it failed', async () => {
    view.offset = 5
    const failed = state({
      state: 'failed',
      version: 3,
      cols: 80,
      rows: 24,
      message: 'The sign-in command ended with code 1.',
    })
    calls.cancelAcpSignIn.mockResolvedValue(failed)
    await render(term)
    await act(async () => button('Try another way')?.click())
    expect(calls.startAcpSignIn).toHaveBeenCalledTimes(1)
    expect(statuses.at(-1)).toMatchObject({ id: 's1', version: 0, offset: 0 })
    await act(async () =>
      statuses.at(-1)?.resolve({ ...failed, output: output(0, 'bye') }),
    )
    expect(view.taken).toEqual([[output(0, 'bye'), { ...grid, owner: null }]])
    expect(text()).toContain('The sign-in command ended with code 1.')
  })

  it('says when the terminal cannot be loaded, and Cancel still works', async () => {
    vi.resetModules()
    vi.doMock('./AcpSignInTerminal', () => {
      throw new Error('Failed to fetch a chunk')
    })
    try {
      const { AcpSignInDialog: Fresh } = await import('./AcpSignInDialog')
      const { onOpenChange } = await render(term, Fresh)
      await act(async () => undefined)
      expect(dialog().querySelector('[role="alert"]')?.textContent).toBe(
        'The terminal could not be loaded. Reload the page.',
      )
      await act(async () => button('Cancel')?.click())
      expect(calls.cancelAcpSignIn).toHaveBeenCalledWith('s1')
      expect(onOpenChange).toHaveBeenCalledWith(false)
    } finally {
      vi.doUnmock('./AcpSignInTerminal')
    }
  })
})
