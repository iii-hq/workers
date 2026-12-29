// @vitest-environment jsdom
import { FitAddon } from '@xterm/addon-fit'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/* With the xterm that the shared terminal falls back to, and its own parser:
   what it answers. */
type Input = { data?: string; cols?: number; rows?: number; owner?: string }
const sent = vi.hoisted(() => ({
  inputs: [] as Input[],
}))
vi.mock('@/lib/backend/acp-sign-in', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend/acp-sign-in')>()),
  sendAcpSignInInput: async (_id: string, input: Input) => {
    sent.inputs.push(input)
  },
}))

import { GhosttyTerminalSurface } from '@/components/ui/terminal/src/surface'
import AcpSignInTerminal, { type TerminalReader } from './AcpSignInTerminal'

// jsdom has no canvas: xterm measures its letters another way.
HTMLCanvasElement.prototype.getContext = () => null

let roots: Root[] = []
let reader: TerminalReader | null = null

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: true,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  vi.spyOn(GhosttyTerminalSurface, 'create').mockRejectedValue(
    new Error('no WebAssembly'),
  )
  sent.inputs = []
  reader = null
})

afterEach(() => {
  act(() => {
    for (const r of roots) r.unmount()
  })
  roots = []
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

/** A window, w1, w2, … in the order it opens; `take` feeds the last one. */
async function render(first: boolean, owner: string | null = 'w1') {
  const place = document.body.appendChild(document.createElement('div'))
  const root = createRoot(place)
  const me = `w${roots.push(root)}`
  let mine: TerminalReader | null = null
  await act(async () =>
    root.render(
      <AcpSignInTerminal
        id="s1"
        name="OpenCode"
        cols={80}
        rows={24}
        live
        first={first}
        me={me}
        owner={owner}
        onReader={(r) => {
          mine = reader = r
        }}
        onLeave={() => {}}
      />,
    ),
  )
  await act(async () =>
    vi.waitFor(() => {
      if (!place.querySelector('textarea')) throw new Error('no xterm yet')
    }),
  )
  return () => mine
}

/** Writes and waits for xterm to parse it. */
async function take(
  start: number,
  text: string,
  owner: string | null = 'w1',
  cols = 80,
  to: (TerminalReader | null)[] = [reader],
) {
  const bytes = new TextEncoder().encode(text)
  await act(async () => {
    for (const r of to) r?.take({ start, bytes }, { cols, rows: 24, owner })
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
}

const QUERIES = '\x1b[c\x1b[6n\x1b]11;?\x07Paste the code: '
const typed = () => sent.inputs.flatMap((i) => (i.data ? [i.data] : []))

describe('the sign-in terminal with xterm', () => {
  it('a first window answers the queries in what it gets first', async () => {
    await render(true)
    await take(0, QUERIES)
    expect(typed().join('')).toContain('\x1b[1;1R')
  })

  it('of two windows open before the terminal starts, only its owner answers', async () => {
    const both = [(await render(true))(), (await render(true))()]
    await take(0, '\x1b[6n', 'w1', 80, both)
    expect(sent.inputs).toEqual([{ data: '\x1b[1;1R' }])
  })

  it('a window opened on a sign-in that runs already answers nothing', async () => {
    await render(false, 'w9')
    await take(0, QUERIES, 'w9')
    await take(QUERIES.length, '\x1b[6n', 'w9')
    expect(typed()).toEqual([])
  })

  it('a window answers while the worker names it, and not once another takes over', async () => {
    await render(false, 'w9')
    document.querySelector('textarea')?.focus()
    await take(0, '\x1b[6n', 'w9')
    expect(typed()).toEqual([])
    await take(4, '\x1b[6n', 'w1')
    expect(typed()).toEqual(['\x1b[1;1R'])
    // The focus stays in this window while the person types on a phone.
    await take(8, '\x1b[6n', 'w2', 46)
    expect(typed()).toHaveLength(1)
  })

  it('a window opened later answers what comes next, but not the kept output', async () => {
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(
      new DOMRect(0, 0, 800, 400),
    )
    vi.spyOn(FitAddon.prototype, 'proposeDimensions').mockReturnValue({
      cols: 100,
      rows: 24,
    })
    await render(false)
    expect(sent.inputs).toEqual([{ cols: 100, rows: 24 }])
    await take(0, QUERIES, 'w1', 100)
    expect(typed()).toEqual([])
    await take(QUERIES.length, '\x1b[6n', 'w1', 100)
    expect(typed()).toHaveLength(1)
  })

  it('of two windows on one size, the one opened last answers', async () => {
    const first = await render(true)
    await take(0, 'a', 'w1')
    const second = await render(false, 'w2')
    const both = [first(), second()]
    await take(0, 'a', 'w2', 80, both)
    await take(1, '\x1b[6n', 'w2', 80, both)
    // The answer of w1 would carry its claim: it does not own the terminal.
    expect(sent.inputs).toEqual([{ data: '\x1b[1;2R' }])
  })

  // A program can ask (DECSET 1004) to be told when the focus comes and goes.
  it('only the owner reports its focus, and a report takes nothing', async () => {
    await render(true)
    const textarea = document.querySelector('textarea')
    textarea?.focus()
    await take(0, '\x1b[?1004h', 'w1')
    expect(typed()).toEqual(['\x1b[I'])
    const before = sent.inputs.length
    await take(8, 'x', 'w2')
    await take(9, '\x1b[?1004h', 'w2')
    textarea?.blur()
    await take(17, 'y', 'w2')
    expect(sent.inputs).toHaveLength(before)
    // Coming back does, and the program hears of it.
    textarea?.focus()
    await take(18, 'z', 'w2')
    expect(sent.inputs.slice(before)).toEqual([{ data: '\x1b[I', owner: 'w1' }])
  })

  it('answers nothing in the kept output a reset writes again', async () => {
    await render(true)
    await take(0, 'a')
    await take(10, QUERIES)
    expect(typed()).toEqual([])
    await take(10 + QUERIES.length, '\x1b[6n')
    expect(typed()).toHaveLength(1)
  })

  it('answers nothing in two resets taken before xterm parses either', async () => {
    await render(true)
    await take(0, 'a')
    const bytes = new TextEncoder().encode('\x1b[6n')
    const grid = { cols: 80, rows: 24, owner: 'w1' }
    await act(async () => {
      reader?.take({ start: 10, bytes }, grid)
      reader?.take({ start: 20, bytes }, grid)
      await new Promise((resolve) => setTimeout(resolve, 20))
    })
    expect(typed()).toEqual([])
  })

  it('reads out new output while the focus is in the terminal', async () => {
    await render(true)
    const region = document.querySelector('[aria-live="polite"].sr-only')
    const wait = () =>
      act(() => new Promise((resolve) => setTimeout(resolve, 600)))
    await take(0, 'unheard ')
    await wait()
    expect(region?.textContent).toBe('')
    document.querySelector('textarea')?.focus()
    await take(8, '\x1b[1mPaste')
    await take(17, '\x1b[0m the code:\r\n')
    await wait()
    expect(region?.textContent).toBe('Paste the code:')
    // Nor is what somebody typed and the program sends back, in parts.
    const field = document.querySelector('textarea') as HTMLTextAreaElement
    for (const key of 'abc') {
      field.dispatchEvent(
        new KeyboardEvent('keypress', { key, charCode: key.charCodeAt(0) }),
      )
    }
    expect(typed().join('')).toContain('a')
    await take(33, 'ab')
    await wait()
    await take(35, 'c')
    await wait()
    expect(region?.textContent).toBe('Paste the code:')
    // Kept output is not new.
    await take(100, 'old')
    await wait()
    expect(region?.textContent).toBe('Paste the code:')
  })
})
