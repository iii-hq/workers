// @vitest-environment jsdom
import { act, useLayoutEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/* xterm as a recorder: what the view writes, and the handlers it gives. */
const xterm = vi.hoisted(() => {
  class FakeTerminal {
    static last: FakeTerminal | null = null
    log: string[] = []
    written: number[][] = []
    pasted: string[] = []
    cols: number
    rows: number
    options: Record<string, unknown>
    modes = { applicationCursorKeysMode: false }
    keys: ((e: KeyboardEvent) => boolean) | null = null
    data: ((data: string) => void) | null = null
    disposed = false
    constructor(options: Record<string, unknown>) {
      this.options = { ...options }
      this.cols = options.cols as number
      this.rows = options.rows as number
      FakeTerminal.last = this
    }
    loadAddon(addon: { activate?: (t: FakeTerminal) => void }) {
      addon.activate?.(this)
    }
    open() {}
    write(bytes: Uint8Array, done?: () => void) {
      this.log.push('write')
      this.written.push([...bytes])
      done?.()
    }
    paste(text: string) {
      this.pasted.push(text)
    }
    reset() {
      this.log.push('reset')
    }
    resize(cols: number, rows: number) {
      this.log.push(`resize ${cols}x${rows}`)
      this.cols = cols
      this.rows = rows
    }
    attachCustomKeyEventHandler(handler: (e: KeyboardEvent) => boolean) {
      this.keys = handler
    }
    onData(handler: (data: string) => void) {
      this.data = handler
      return { dispose() {} }
    }
    dispose() {
      this.disposed = true
    }
  }
  const fit = { proposal: { cols: 80, rows: 24 } as object | undefined }
  class FakeFit {
    proposeDimensions() {
      return fit.proposal
    }
  }
  const links = {
    handler: null as ((e: MouseEvent, uri: string) => void) | null,
  }
  class FakeWebLinks {
    constructor(handler: (e: MouseEvent, uri: string) => void) {
      links.handler = handler
    }
  }
  return { FakeTerminal, FakeFit, FakeWebLinks, fit, links }
})
vi.mock('@xterm/xterm', () => ({ Terminal: xterm.FakeTerminal }))
vi.mock('@xterm/addon-fit', () => ({ FitAddon: xterm.FakeFit }))
vi.mock('@xterm/addon-web-links', () => ({ WebLinksAddon: xterm.FakeWebLinks }))
vi.mock('@xterm/xterm/css/xterm.css', () => ({}))

/** The input calls in flight, answered by the test. */
const sent = vi.hoisted(() => ({
  calls: [] as {
    id: string
    input: { data?: string; cols?: number; rows?: number }
    resolve: () => void
    reject: (e: unknown) => void
  }[],
}))
vi.mock('@/lib/backend/acp-sign-in', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend/acp-sign-in')>()),
  sendAcpSignInInput: (
    id: string,
    input: { data?: string; cols?: number; rows?: number },
  ) =>
    new Promise<void>((resolve, reject) =>
      sent.calls.push({ id, input, resolve, reject }),
    ),
}))
const copy = vi.hoisted(() => vi.fn(async () => true))
vi.mock('@/lib/clipboard', () => ({ copyTextToClipboard: copy }))

import AcpSignInTerminal, { type TerminalReader } from './AcpSignInTerminal'

type Props = Parameters<typeof AcpSignInTerminal>[0]

let root: Root | null = null
let reader: TerminalReader | null = null
let readers: (TerminalReader | null)[] = []
let resized: (() => void) | null = null
let watching = false
/** Runs in each commit, before React's passive effects. */
let committed: (() => void) | null = null

function stubPointer(fine: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: fine,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  stubPointer(true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: () => void) {
        resized = callback
      }
      observe() {
        watching = true
      }
      disconnect() {
        watching = false
      }
    },
  )
  sent.calls = []
  readers = []
  reader = null
  resized = null
  watching = false
  committed = null
  xterm.fit.proposal = { cols: 80, rows: 24 }
  xterm.links.handler = null
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  copy.mockClear()
})

const onLeave = vi.fn()

function Window(props: Props) {
  useLayoutEffect(() => committed?.())
  return <AcpSignInTerminal {...props} />
}

async function render(over: Partial<Props> = {}) {
  const props: Props = {
    id: 's1',
    name: 'OpenCode',
    cols: 80,
    rows: 24,
    live: true,
    first: false,
    onReader: (r) => {
      reader = r
      readers.push(r)
    },
    onLeave,
    ...over,
  }
  root ??= createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root?.render(<Window {...props} />))
  return (next: Partial<Props>) =>
    act(async () => root?.render(<Window {...props} {...next} />))
}

const term = () => {
  const t = xterm.FakeTerminal.last
  if (!t) throw new Error('no terminal')
  return t
}
const bytes = (start: number, end: number) =>
  Uint8Array.from({ length: end - start }, (_, i) => start + i)
const take = (start: number, end: number, cols = 80, rows = 24) =>
  act(() => reader?.take({ start, bytes: bytes(start, end) }, cols, rows))
const type = (data: string) => act(() => term().data?.(data))
const inputs = () => sent.calls.map((c) => c.input)
/** Answer the newest input call. */
async function answerInput() {
  await act(async () => sent.calls.at(-1)?.resolve())
}
const button = (label: string) =>
  [...document.body.querySelectorAll('button, a')].find(
    (b) => b.textContent?.trim() === label,
  ) as HTMLElement | undefined
const key = (k: string, more: Partial<KeyboardEventInit> = {}) =>
  new KeyboardEvent('keydown', { key: k, cancelable: true, ...more })

describe('the sign-in terminal', () => {
  it('each_byte_is_written_once', async () => {
    await render()
    await take(0, 5)
    await take(3, 9)
    await take(2, 4)
    expect(term().written).toEqual([
      [0, 1, 2, 3, 4],
      [5, 6, 7, 8],
    ])
    expect(reader?.offset()).toBe(9)
    expect(term().log).not.toContain('reset')
  })

  // xterm parses a write later; a repaint must not land in the old grid.
  it('the_size_comes_before_the_output', async () => {
    await render()
    await take(0, 3, 100, 30)
    expect(term().log).toEqual(['resize 100x30', 'write'])
  })

  it('a_gap_resets_and_asks_for_a_repaint', async () => {
    await render()
    await take(0, 3)
    await take(10, 12, 90, 20)
    expect(term().log).toEqual(['write', 'resize 90x20', 'reset', 'write'])
    expect(term().written.at(-1)).toEqual([10, 11])
    expect(reader?.offset()).toBe(12)
    expect(inputs()).toEqual([{ cols: 90, rows: 20 }])
  })

  it('what_is_typed_meanwhile_goes_in_one_next_call', async () => {
    await render()
    await type('a')
    await type('é')
    await type('🙂')
    await type('\r')
    expect(inputs()).toEqual([{ data: 'a' }])
    await answerInput()
    expect(inputs()).toEqual([{ data: 'a' }, { data: 'é🙂\r' }])
    expect(sent.calls.every((c) => c.id === 's1')).toBe(true)
  })

  it('cuts a long paste in slices that never split an emoji', async () => {
    await render()
    await type(`${'x'.repeat(16_383)}🙂`)
    expect(inputs()).toEqual([{ data: 'x'.repeat(16_383) }])
    await answerInput()
    expect(inputs().at(-1)).toEqual({ data: '🙂' })
  })

  // It may have arrived: sent again, it would be typed twice.
  it('does not send a failed call again, and goes on with what came after', async () => {
    await render()
    await type('a')
    await type('b')
    await act(async () => sent.calls[0].reject(new Error('timeout')))
    expect(inputs()).toEqual([{ data: 'a' }, { data: 'b' }])
  })

  // Else it keeps the few rows a phone left, with the link out of sight.
  it.each([true, false])(
    'sends its size when it opens, and then as its box changes (first: %s)',
    async (first) => {
      xterm.fit.proposal = { cols: 100, rows: 30 }
      await render({ first, cols: 46, rows: 6 })
      expect(inputs()).toEqual([{ cols: 100, rows: 30 }])
      await answerInput()
      xterm.fit.proposal = { cols: 120, rows: 30 }
      await act(async () => resized?.())
      expect(inputs().at(-1)).toEqual({ cols: 120, rows: 30 })
    },
  )

  it('sends no size once another device set one, until the person types', async () => {
    xterm.fit.proposal = { cols: 100, rows: 30 }
    const update = await render({ first: true })
    await answerInput()
    await update({ cols: 100, rows: 30 })
    await update({ cols: 46, rows: 24 })
    await act(async () => resized?.())
    expect(inputs()).toEqual([{ cols: 100, rows: 30 }])
    await type('a')
    expect(inputs().at(-1)).toEqual({ data: 'a', cols: 100, rows: 30 })
  })

  it('keeps its size while the worker answers its earlier ones', async () => {
    xterm.fit.proposal = { cols: 100, rows: 30 }
    const update = await render({ first: true })
    xterm.fit.proposal = { cols: 110, rows: 30 }
    await act(async () => resized?.())
    await update({ cols: 100, rows: 30 })
    await answerInput()
    await update({ cols: 110, rows: 30 })
    await answerInput()
    xterm.fit.proposal = { cols: 120, rows: 30 }
    await act(async () => resized?.())
    expect(inputs()).toEqual([
      { cols: 100, rows: 30 },
      { cols: 110, rows: 30 },
      { cols: 120, rows: 30 },
    ])
  })

  it('sends the way back when its box changes and changes back before the worker answers', async () => {
    const update = await render({ first: true })
    xterm.fit.proposal = { cols: 100, rows: 30 }
    await act(async () => resized?.())
    xterm.fit.proposal = { cols: 80, rows: 24 }
    await act(async () => resized?.())
    await answerInput()
    expect(inputs()).toEqual([{ cols: 100, rows: 30 }])
    await update({ cols: 100, rows: 30 })
    expect(inputs().at(-1)).toEqual({ cols: 80, rows: 24 })
  })

  // A phone's keyboard opens in steps: the next answer can come between the
  // commit for the one before it and React's passive effects.
  it('a render for an older size never undoes a newer one', async () => {
    const update = await render({ first: true })
    for (const cols of [100, 110]) {
      xterm.fit.proposal = { cols, rows: 30 }
      await act(async () => resized?.())
      await answerInput()
    }
    const output = { start: 0, bytes: new Uint8Array([1]) }
    committed = () => reader?.take(output, 110, 30)
    await update({ cols: 100, rows: 30 })
    expect(xterm.FakeTerminal.last?.cols).toBe(110)
    xterm.fit.proposal = { cols: 120, rows: 30 }
    await act(async () => resized?.())
    expect(inputs().at(-1)).toEqual({ cols: 120, rows: 30 })
  })

  it('an answer that skips an older size of its own makes that one stale too', async () => {
    xterm.fit.proposal = { cols: 100, rows: 30 }
    const update = await render({ first: true })
    await answerInput()
    xterm.fit.proposal = { cols: 110, rows: 30 }
    await act(async () => resized?.())
    await answerInput()
    await update({ cols: 110, rows: 30 })
    // Another device sets the size this window sent first.
    await update({ cols: 100, rows: 30 })
    xterm.fit.proposal = { cols: 120, rows: 30 }
    await act(async () => resized?.())
    expect(inputs()).toEqual([
      { cols: 100, rows: 30 },
      { cols: 110, rows: 30 },
    ])
  })

  // The worker repaints on a size it has: every key would flicker.
  it('sends its size once, not again with each key before the worker answers', async () => {
    xterm.fit.proposal = { cols: 100, rows: 30 }
    await render()
    await type('a')
    await answerInput()
    await answerInput()
    await type('b')
    expect(inputs()).toEqual([
      { cols: 100, rows: 30 },
      { data: 'a' },
      { data: 'b' },
    ])
  })

  it('sends no size with what is typed when the worker has it already', async () => {
    await render()
    await type('a')
    expect(inputs()).toEqual([{ data: 'a' }])
  })

  it('the_size_is_the_workers', async () => {
    xterm.fit.proposal = { cols: 120, rows: 40 }
    const update = await render({ cols: 80, rows: 24 })
    expect([term().cols, term().rows]).toEqual([80, 24])
    await update({ cols: 90, rows: 20 })
    expect([term().cols, term().rows]).toEqual([90, 20])
  })

  it('leaves on F6, live or not, and keeps Escape and Tab only while live', async () => {
    const update = await render()
    const keys = (e: KeyboardEvent) => term().keys?.(e)

    const f6 = key('F6')
    expect(keys(f6)).toBe(false)
    expect(f6.defaultPrevented).toBe(true)
    expect(onLeave).toHaveBeenCalledTimes(1)
    const back = key('Tab', { shiftKey: true })
    expect(keys(back)).toBe(true)
    expect(back.defaultPrevented).toBe(true)
    expect(keys(key('Escape'))).toBe(true)
    expect(keys(key('Tab'))).toBe(true)
    expect(term().options.disableStdin).toBe(false)

    await update({ live: false })
    const esc = key('Escape')
    expect(keys(esc)).toBe(false)
    expect(esc.defaultPrevented).toBe(false)
    expect(keys(key('Tab'))).toBe(false)
    expect(keys(key('F6'))).toBe(false)
    expect(onLeave).toHaveBeenCalledTimes(2)
    expect(term().options.disableStdin).toBe(true)
  })

  it('shows a link with its whole address and opens nothing by itself', async () => {
    const open = vi.fn()
    vi.stubGlobal('open', open)
    await render()
    const address = 'https://example.com/device?code=ABCD-EFGH&very=long'
    await act(async () =>
      xterm.links.handler?.(new MouseEvent('click'), address),
    )
    expect(open).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain(address)
    const link = button('Open example.com ↗') as HTMLAnchorElement
    expect(link.getAttribute('href')).toBe(address)
    expect(link.target).toBe('_blank')
    expect(link.rel).toBe('noopener noreferrer')

    await act(async () => button('Copy link')?.click())
    expect(copy).toHaveBeenCalledWith(address)
    await act(async () => button('Not now')?.click())
    expect(document.body.textContent).not.toContain(address)

    // The handler xterm calls for a link the program marked (OSC 8).
    const osc = term().options.linkHandler as {
      activate: (e: MouseEvent, text: string) => void
    }
    await act(async () => osc.activate(new MouseEvent('click'), address))
    expect(document.body.textContent).toContain(address)
  })

  it('shows nothing for a link that is not http or https', async () => {
    await render()
    await act(async () =>
      xterm.links.handler?.(new MouseEvent('click'), 'javascript:alert(1)'),
    )
    expect(document.body.textContent).not.toContain('javascript')
    expect(button('Not now')).toBeUndefined()
  })

  it('names its box, and gives a pointer the F6 hint', async () => {
    await render()
    expect(
      document.body.querySelector(
        '[aria-label="Sign-in terminal of OpenCode"]',
      ),
    ).not.toBeNull()
    expect(document.body.textContent).toContain(
      'Press F6 to leave the terminal.',
    )
    expect(document.body.querySelector('input')).toBeNull()
  })

  describe('on touch', () => {
    beforeEach(() => stubPointer(false))

    it('types the field with Send, without Enter', async () => {
      await render()
      expect(document.body.textContent).not.toContain('Press F6')
      const field = document.body.querySelector('input') as HTMLInputElement
      expect(field.getAttribute('aria-label')).toBe('Paste or type here…')
      expect(field.placeholder).toBe('Paste or type here…')
      await act(async () => {
        const set = Object.getOwnPropertyDescriptor(
          HTMLInputElement.prototype,
          'value',
        )?.set
        set?.call(field, 'sk-key')
        field.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () => button('Send')?.click())
      expect(term().pasted).toEqual(['sk-key'])
      expect(field.value).toBe('')
    })

    it.each([
      [false, ['\x1b', '\t', '\x1b[A', '\x1b[B', '\r']],
      [true, ['\x1b', '\t', '\x1bOA', '\x1bOB', '\r']],
    ])('sends each key, application cursor mode %s', async (app, sequences) => {
      await render()
      term().modes.applicationCursorKeysMode = app
      for (const label of ['Esc', 'Tab', '↑', '↓', 'Enter']) {
        const b = button(label) as HTMLElement
        const down = new Event('pointerdown', {
          bubbles: true,
          cancelable: true,
        })
        b.dispatchEvent(down)
        // The phone's keyboard stays up.
        expect(down.defaultPrevented).toBe(true)
        await act(async () => b.click())
        await answerInput()
      }
      expect(inputs().map((i) => i.data)).toEqual(sequences)
    })

    it('offers no keys once the command ended', async () => {
      await render({ live: false })
      expect(document.body.querySelector('input')).toBeNull()
      expect(button('Enter')).toBeUndefined()
    })
  })

  it('lets go of its reader and its terminal when it goes', async () => {
    await render()
    const t = term()
    expect(readers.at(-1)).not.toBeNull()
    expect(watching).toBe(true)
    act(() => root?.unmount())
    root = null
    expect(readers.at(-1)).toBeNull()
    expect(watching).toBe(false)
    expect(t.disposed).toBe(true)
  })
})
