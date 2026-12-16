// @vitest-environment jsdom
import { FitAddon } from '@xterm/addon-fit'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/* With xterm's own parser: what it answers, and its live region. */
const sent = vi.hoisted(() => ({
  inputs: [] as { data?: string; cols?: number; rows?: number }[],
}))
vi.mock('@/lib/backend/acp-sign-in', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend/acp-sign-in')>()),
  sendAcpSignInInput: async (
    _id: string,
    input: { data?: string; cols?: number; rows?: number },
  ) => {
    sent.inputs.push(input)
  },
}))

import AcpSignInTerminal, { type TerminalReader } from './AcpSignInTerminal'

// jsdom has no canvas: xterm measures its letters another way.
HTMLCanvasElement.prototype.getContext = () => null

let root: Root | null = null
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
  sent.inputs = []
  reader = null
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

async function render(first: boolean) {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root?.render(
      <AcpSignInTerminal
        id="s1"
        name="OpenCode"
        cols={80}
        rows={24}
        live
        first={first}
        onReader={(r) => {
          reader = r
        }}
        onLeave={() => {}}
      />,
    ),
  )
}

/** Writes and waits for xterm to parse it. */
async function take(start: number, text: string, cols = 80) {
  const bytes = new TextEncoder().encode(text)
  await act(async () => {
    reader?.take({ start, bytes }, cols, 24)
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

  it('a window opened on a sign-in that runs already answers nothing', async () => {
    await render(false)
    await take(0, QUERIES)
    await take(QUERIES.length, '\x1b[6n')
    expect(sent.inputs).toEqual([])
  })

  it('a window answers from when the focus came into it until another device takes over', async () => {
    await render(false)
    document.querySelector('textarea')?.focus()
    await take(0, '\x1b[6n')
    expect(typed()).toEqual([])
    await take(4, '\x1b[6n')
    expect(typed()).toEqual(['\x1b[1;1R'])
    // The focus stays in this window while the person types on a phone.
    await take(8, '\x1b[6n', 46)
    expect(typed()).toHaveLength(1)
  })

  // The other windows stop when they see its size: else nobody answers.
  it('a window opened later answers once the worker has its size, but not the kept output', async () => {
    vi.spyOn(FitAddon.prototype, 'proposeDimensions').mockReturnValue({
      cols: 100,
      rows: 24,
    })
    await render(false)
    expect(sent.inputs).toEqual([{ cols: 100, rows: 24 }])
    await take(0, QUERIES, 100)
    expect(typed()).toEqual([])
    await take(QUERIES.length, '\x1b[6n', 100)
    expect(typed()).toHaveLength(1)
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
    await act(async () => {
      reader?.take({ start: 10, bytes }, 80, 24)
      reader?.take({ start: 20, bytes }, 80, 24)
      await new Promise((resolve) => setTimeout(resolve, 20))
    })
    expect(typed()).toEqual([])
  })

  it('speaks only while the focus is in the terminal, and not its backlog', async () => {
    await render(true)
    const box = document.querySelector('[role="group"]') as HTMLElement
    const region = box.querySelector('.live-region') as HTMLElement
    expect(region.getAttribute('aria-live')).toBe('off')
    region.textContent = 'old spinner frames'
    box.querySelector('textarea')?.focus()
    expect(region.getAttribute('aria-live')).toBe('assertive')
    expect(region.textContent).toBe('')
    box.querySelector('textarea')?.blur()
    expect(region.getAttribute('aria-live')).toBe('off')
  })
})
