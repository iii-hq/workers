import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({}))
vi.mock('@xterm/xterm', () => ({ Terminal: class {} }))
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class {} }))

const { createOrderedWriter } = await import('./index')

/** Output of one session, in the order it arrives. */
function terminal() {
  let shown = ''
  const onStall = vi.fn()
  const writer = createOrderedWriter({
    write: (bytes) => {
      shown += new TextDecoder().decode(bytes)
    },
    onApplied: () => {},
    onEof: () => {},
    onStall,
  })
  const piece = (sequence: number) =>
    writer.feed({
      session_id: 's',
      sequence,
      data: btoa(String(sequence)),
      eof: false,
      exit_code: null,
      signal: null,
      error: null,
    })
  return { writer, piece, onStall, shown: () => shown }
}

describe('createOrderedWriter', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('waits for a piece that is only late', () => {
    const { piece, onStall, shown } = terminal()
    piece(2)
    vi.advanceTimersByTime(3_000)
    piece(1)
    vi.advanceTimersByTime(60_000)
    expect(shown()).toBe('12')
    expect(onStall).not.toHaveBeenCalled()
  })

  it('goes on through a flood in which pieces keep overtaking each other', () => {
    const { piece, onStall, shown } = terminal()
    for (let n = 1; n < 80; n += 2) {
      piece(n + 1)
      vi.advanceTimersByTime(400)
      piece(n)
    }
    expect(onStall).not.toHaveBeenCalled()
    expect(shown()).toHaveLength(9 + 71 * 2)
  })

  it('asks for a piece that is lost, once nothing comes any more', () => {
    const { piece, onStall } = terminal()
    piece(2)
    vi.advanceTimersByTime(4_999)
    expect(onStall).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(onStall).toHaveBeenCalledTimes(1)
  })

  it('asks after ten seconds, whatever else comes', () => {
    const { piece, onStall } = terminal()
    for (let n = 2; n < 22; n += 1) {
      piece(n)
      vi.advanceTimersByTime(500)
    }
    expect(onStall).toHaveBeenCalledTimes(1)
  })

  it('asks for nothing after another session has taken over, or the page is gone', () => {
    for (const end of ['reset', 'dispose'] as const) {
      const { writer, piece, onStall } = terminal()
      piece(2)
      if (end === 'reset') writer.reset(0)
      else writer.dispose()
      vi.advanceTimersByTime(60_000)
      expect(onStall).not.toHaveBeenCalled()
    }
  })
})
