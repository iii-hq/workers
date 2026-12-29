// @vitest-environment jsdom
import { act, type ComponentProps, useLayoutEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  SharedTerminal,
  SharedTerminalHandle,
} from '@/components/ui/terminal'

/* The shared terminal as a recorder: what the view gives it, and what it sends
   to the program. */
const fake = vi.hoisted(() => ({
  /** The grid that fits the window. */
  fits: { cols: 80, rows: 24 },
  last: null as FakeTerminal | null,
  broken: false,
}))
interface FakeTerminal {
  props: ComponentProps<typeof SharedTerminal>
  log: string[]
  written: number[][]
  /** Whether each write was of old output, whose queries get no answer. */
  replayed: boolean[]
  pasted: string[]
  /** False while it has no engine yet. */
  ready: boolean
  pressed: string[]
  cols: number
  rows: number
  data: ((data: Uint8Array) => void) | null
}
vi.mock('@/components/ui/terminal', async () => {
  const { useEffect, useImperativeHandle, useRef } = await import('react')
  return {
    SharedTerminal(props: ComponentProps<typeof SharedTerminal>) {
      if (fake.broken) throw new Error('no engine')
      const ref = useRef<FakeTerminal>(null)
      ref.current ??= {
        props,
        log: [],
        written: [],
        replayed: [],
        pasted: [],
        ready: true,
        pressed: [],
        cols: 0,
        rows: 0,
        data: null,
      }
      const t = ref.current
      t.props = props
      fake.last = t
      useImperativeHandle(
        props.ref,
        () =>
          ({
            write: (
              data: Uint8Array,
              { replayed = false }: { replayed?: boolean } = {},
            ) => {
              t.log.push('write')
              t.written.push([...data])
              t.replayed.push(replayed)
            },
            reset: () => t.log.push('reset'),
            resize: (cols: number, rows: number) => {
              if (t.cols) t.log.push(`resize ${cols}x${rows}`)
              t.cols = cols
              t.rows = rows
            },
            paste: (text: string) => {
              if (t.ready) t.pasted.push(text)
              return t.ready
            },
            press: ({ key }: { key: string }) => t.pressed.push(key),
            onData: (listener: (data: Uint8Array) => void) => {
              t.data = listener
              return () => {
                t.data = null
              }
            },
          }) as unknown as SharedTerminalHandle,
        [t],
      )
      useEffect(() => props.onResize?.(fake.fits.cols, fake.fits.rows), [])
      return null
    },
  }
})

type Input = { data?: string; cols?: number; rows?: number; owner?: string }
/** The input calls in flight, answered by the test. */
const sent = vi.hoisted(() => ({
  calls: [] as {
    id: string
    input: Input
    resolve: () => void
    reject: (e: unknown) => void
  }[],
}))
vi.mock('@/lib/backend/acp-sign-in', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend/acp-sign-in')>()),
  sendAcpSignInInput: (id: string, input: Input) =>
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
/** The window has another size now: `fake.fits`. */
const resized = () => term().props.onResize?.(fake.fits.cols, fake.fits.rows)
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
  sent.calls = []
  readers = []
  reader = null
  committed = null
  fake.fits = { cols: 80, rows: 24 }
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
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
    me: 'w1',
    // The worker names this window: it was opened last.
    owner: 'w1',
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

const box = () => document.body.querySelector('[role="group"]') as HTMLElement
const term = () => {
  const t = fake.last
  if (!t) throw new Error('no terminal')
  return t
}
const bytes = (start: number, end: number) =>
  Uint8Array.from({ length: end - start }, (_, i) => start + i)
const take = (
  start: number,
  end: number,
  cols = 80,
  rows = 24,
  owner: string | null = 'w1',
) =>
  act(() =>
    reader?.take({ start, bytes: bytes(start, end) }, { cols, rows, owner }),
  )
const type = (data: string) =>
  act(() => term().data?.(new TextEncoder().encode(data)))
const inputs = () => sent.calls.map((c) => c.input)
/** Answer the newest input call. */
async function answerInput() {
  await act(async () => sent.calls.at(-1)?.resolve())
}
/** The focus comes into the terminal, which reports it in between if asked to. */
const comeIn = (report = () => {}) => {
  const field = box().appendChild(document.createElement('textarea'))
  field.addEventListener('focus', report)
  field.focus()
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

  // A repaint must not land in the old grid.
  it('the_size_comes_before_the_output', async () => {
    await render()
    await take(0, 3, 100, 30)
    expect(term().log).toEqual(['resize 100x30', 'write'])
  })

  it('a_gap_resets_and_asks_for_a_repaint', async () => {
    await render()
    await take(0, 3)
    await take(10, 12)
    expect(term().log).toEqual(['write', 'reset', 'write'])
    expect(term().written.at(-1)).toEqual([10, 11])
    expect(reader?.offset()).toBe(12)
    expect(inputs()).toEqual([{ cols: 80, rows: 24 }])
  })

  // A window that only watches must not take the terminal.
  it('a repaint after a gap takes nothing', async () => {
    await render({ owner: 'w9' })
    await take(0, 3, 80, 24, 'w9')
    await take(10, 12, 80, 24, 'w9')
    expect(inputs()).toEqual([{ cols: 80, rows: 24 }])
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
      fake.fits = { cols: 100, rows: 30 }
      await render({ first, cols: 46, rows: 6 })
      expect(inputs()).toEqual([{ cols: 100, rows: 30 }])
      await answerInput()
      fake.fits = { cols: 120, rows: 30 }
      await act(async () => resized())
      expect(inputs().at(-1)).toEqual({ cols: 120, rows: 30 })
    },
  )

  // The worker named the window that was opened last: the person is there.
  it.each([true, false])(
    'leaves the terminal to its owner until the person types (first: %s)',
    async (first) => {
      fake.fits = { cols: 100, rows: 30 }
      await render({ first, owner: 'w9' })
      expect(inputs()).toEqual([])
      await type('a')
      expect(inputs()).toEqual([
        { data: 'a', cols: 100, rows: 30, owner: 'w1' },
      ])
    },
  )

  it('sends no size once another window took the terminal, until the person types', async () => {
    fake.fits = { cols: 100, rows: 30 }
    const update = await render({ first: true })
    await answerInput()
    await update({ cols: 100, rows: 30 })
    await update({ cols: 46, rows: 24, owner: 'w2' })
    await act(async () => resized())
    expect(inputs()).toEqual([{ cols: 100, rows: 30 }])
    await type('a')
    expect(inputs().at(-1)).toEqual({
      data: 'a',
      cols: 100,
      rows: 30,
      owner: 'w1',
    })
  })

  it('drops a size that waits when another window takes the terminal', async () => {
    const update = await render()
    await type('a')
    fake.fits = { cols: 100, rows: 30 }
    await act(async () => resized())
    await update({ owner: 'w2' })
    await answerInput()
    expect(inputs()).toEqual([{ data: 'a' }])
  })

  // Back from a phone, the desktop has its grid again without a key.
  it.each([
    ['focus', () => comeIn()],
    [
      'the page that becomes visible',
      () => {
        vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible')
        document.dispatchEvent(new Event('visibilitychange'))
      },
    ],
  ])('%s takes the terminal back with its size', async (_, come) => {
    fake.fits = { cols: 100, rows: 30 }
    const update = await render()
    await answerInput()
    await update({ cols: 46, rows: 24, owner: 'w2' })
    await act(async () => come())
    expect(inputs()).toEqual([
      { cols: 100, rows: 30 },
      { owner: 'w1', cols: 100, rows: 30 },
    ])
  })

  it('a stale state that still names the other owner does not cancel its claim', async () => {
    await render({ owner: 'w9' })
    await act(async () => comeIn())
    await type('x')
    await take(0, 3, 80, 24, 'w9')
    await answerInput()
    expect(inputs()).toEqual([{ owner: 'w1' }, { data: 'x', owner: 'w1' }])
  })

  // Else a window that is gone takes the terminal from the one that is open.
  it('what still waits when the window goes is typed, but takes nothing', async () => {
    fake.fits = { cols: 100, rows: 30 }
    await render({ owner: 'w9' })
    await type('a')
    fake.fits = { cols: 110, rows: 30 }
    await type('b')
    await act(async () => root?.unmount())
    await answerInput()
    expect(inputs()).toEqual([
      { data: 'a', cols: 100, rows: 30, owner: 'w1' },
      { data: 'b' },
    ])
  })

  // What is typed is never sent again: it may have arrived.
  it('sends a failed size again with the next key, not by itself', async () => {
    fake.fits = { cols: 100, rows: 30 }
    await render()
    await act(async () => sent.calls[0].reject(new Error('timeout')))
    expect(inputs()).toEqual([{ cols: 100, rows: 30 }])
    await type('a')
    expect(inputs().at(-1)).toEqual({ data: 'a', cols: 100, rows: 30 })
  })

  it('sends nothing once the command ended', async () => {
    fake.fits = { cols: 100, rows: 30 }
    await render({ live: false, owner: 'w9' })
    await act(async () => comeIn())
    await take(0, 3, 80, 24, 'w9')
    await take(10, 12, 80, 24, 'w9')
    expect(inputs()).toEqual([])
  })

  it('keeps its size while the worker answers its earlier ones', async () => {
    fake.fits = { cols: 100, rows: 30 }
    const update = await render({ first: true })
    fake.fits = { cols: 110, rows: 30 }
    await act(async () => resized())
    await update({ cols: 100, rows: 30 })
    await answerInput()
    await update({ cols: 110, rows: 30 })
    await answerInput()
    fake.fits = { cols: 120, rows: 30 }
    await act(async () => resized())
    expect(inputs()).toEqual([
      { cols: 100, rows: 30 },
      { cols: 110, rows: 30 },
      { cols: 120, rows: 30 },
    ])
  })

  it('sends the way back when its box changes and changes back before the worker answers', async () => {
    const update = await render({ first: true })
    fake.fits = { cols: 100, rows: 30 }
    await act(async () => resized())
    fake.fits = { cols: 80, rows: 24 }
    await act(async () => resized())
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
      fake.fits = { cols, rows: 30 }
      await act(async () => resized())
      await answerInput()
    }
    const output = { start: 0, bytes: new Uint8Array([1]) }
    committed = () => reader?.take(output, { cols: 110, rows: 30, owner: 'w1' })
    await update({ cols: 100, rows: 30 })
    expect(fake.last?.cols).toBe(110)
    fake.fits = { cols: 120, rows: 30 }
    await act(async () => resized())
    expect(inputs().at(-1)).toEqual({ cols: 120, rows: 30 })
  })

  // The worker repaints on a size it has: every key would flicker.
  it('sends its size once, not again with each key before the worker answers', async () => {
    fake.fits = { cols: 100, rows: 30 }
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
    fake.fits = { cols: 120, rows: 40 }
    const update = await render({ cols: 80, rows: 24 })
    expect([term().cols, term().rows]).toEqual([80, 24])
    await update({ cols: 90, rows: 20 })
    expect([term().cols, term().rows]).toEqual([90, 20])
  })

  it('leaves on F6, live or not, and types nothing once it ended', async () => {
    const update = await render()
    const press = () => {
      const f6 = key('F6', { bubbles: true })
      box().firstElementChild?.dispatchEvent(f6)
      return f6
    }
    box().append(document.createElement('textarea'))
    expect(press().defaultPrevented).toBe(true)
    expect(onLeave).toHaveBeenCalledTimes(1)
    expect(term().props.readOnly).toBe(false)

    await update({ live: false })
    press()
    expect(onLeave).toHaveBeenCalledTimes(2)
    expect(term().props.readOnly).toBe(true)
  })

  // Else every window types its answers. A terminal that is still loading draws
  // the output later: what counts is who had it when the output came.
  it('lets only the window that has the terminal answer', async () => {
    await render({ first: true })
    await take(0, 3)
    await take(3, 6, 80, 24, 'w9')
    await take(6, 9)
    expect(term().replayed).toEqual([false, true, false])
  })

  it('sends an answer without taking the terminal', async () => {
    await render({ owner: 'w9' })
    await act(async () =>
      term().props.onReply?.(new TextEncoder().encode('\x1b[1;1R'), true),
    )
    expect(inputs()).toEqual([{ data: '\x1b[1;1R' }])
  })

  it('tells the program of a new size only from the window that sets it', async () => {
    const report = () =>
      act(async () =>
        term().props.onReply?.(
          new TextEncoder().encode('\x1b[48;24;80t'),
          false,
        ),
      )
    const update = await render({ owner: 'w9' })
    await report()
    expect(inputs()).toEqual([])
    await update({ owner: 'w1' })
    await report()
    expect(inputs()).toEqual([{ data: '\x1b[48;24;80t' }])
  })

  // It throws while it renders, and nothing above the window catches that.
  it('says so in the window when no terminal can be drawn', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const update = await render()
    fake.broken = true
    await update({ cols: 81 })
    fake.broken = false
    expect(document.body.querySelector('[role="alert"]')?.textContent).toBe(
      'The terminal could not be loaded. Reload the page.',
    )
    await take(0, 3)
    expect(reader?.offset()).toBe(3)
  })

  it.each([
    [true, [false, false, true]],
    [false, [true, false, true]],
  ])('answers no query in old output (first: %s)', async (first, replayed) => {
    await render({ first })
    await take(0, 3)
    await take(3, 6)
    // What came between is gone.
    await take(10, 12)
    expect(term().replayed).toEqual(replayed)
  })

  it('a report that the focus left does not take the terminal', async () => {
    await render({ owner: 'w9' })
    await type('\x1b[O')
    expect(inputs()).toEqual([])
    // Nor that it is there, when a program begins to ask.
    await type('\x1b[I')
    expect(inputs()).toEqual([])
    // Coming takes it, and the report goes along.
    await act(async () =>
      comeIn(() => term().data?.(new TextEncoder().encode('\x1b[I'))),
    )
    expect(inputs()).toEqual([{ data: '\x1b[I', owner: 'w1' }])
  })

  it('reports the focus of its own terminal', async () => {
    await render()
    await type('\x1b[I')
    await answerInput()
    await type('\x1b[O')
    expect(inputs().map((i) => i.data)).toEqual(['\x1b[I', '\x1b[O'])
  })

  it('shows a link with its whole address and opens nothing by itself', async () => {
    const open = vi.fn()
    vi.stubGlobal('open', open)
    await render()
    const address = 'https://example.com/device?code=ABCD-EFGH&very=long'
    await act(async () => term().props.onLink?.(address))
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
  })

  it('shows nothing for a link that is not http or https', async () => {
    await render()
    await act(async () => term().props.onLink?.('javascript:alert(1)'))
    expect(document.body.textContent).not.toContain('javascript')
    expect(button('Not now')).toBeUndefined()
  })

  // Dark in both themes, from the design system's tokens.
  it('paints with the tokens of a terminal', async () => {
    await render()
    expect(term().props.className).toContain('bg-terminal text-terminal-ink')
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

    it('keeps the text while the terminal cannot take it yet', async () => {
      await render()
      term().ready = false
      const field = document.body.querySelector('input') as HTMLInputElement
      await act(async () => {
        const set = Object.getOwnPropertyDescriptor(
          HTMLInputElement.prototype,
          'value',
        )?.set
        set?.call(field, 'sk-key')
        field.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () => button('Send')?.click())
      expect(field.value).toBe('sk-key')
    })

    it('hands each key to the terminal, once', async () => {
      await render()
      // The shared terminal's own row stays away.
      expect(term().props.touchKeys).toBe(false)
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
      }
      expect(term().pressed).toEqual([
        'Escape',
        'Tab',
        'ArrowUp',
        'ArrowDown',
        'Enter',
      ])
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
    expect(t.data).not.toBeNull()
    act(() => root?.unmount())
    root = null
    expect(readers.at(-1)).toBeNull()
    expect(t.data).toBeNull()
  })
})
