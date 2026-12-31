import { afterEach, beforeEach, describe, expect, it, type Mock, vi } from 'vitest'
import { AsSaid } from './as-said'
import { createDictationController, type DictationStatus } from './dictation'
import { type DraftPlace, followDictation, type PlacedWords } from './held-place'
import { deliverTranscript } from './mic'

vi.mock('./capture', () => ({ MIC_DENIED: '', MIC_INSECURE: '', startCapture: async () => ({ stop: async () => {} }) }))
vi.mock('@iii-dev/console-ui', () => ({ IconButton: 'button' }))
const copied = vi.hoisted(() => vi.fn(async (_text: string) => true))
vi.mock('@iii-dev/console-ui/format', () => ({ copyText: copied }))

/** No DOM here: a field with the focus, or none. */
class Field {
  disabled = false
  readOnly = false
  isConnected = true
  constructor(private readonly chat: boolean) {}
  closest = (selector: string) => (this.chat && selector.includes('lexical') ? this : null)
}
const focus = (field: Field | null) => vi.stubGlobal('document', { activeElement: field })

beforeEach(() => {
  vi.useFakeTimers()
  copied.mockClear()
  vi.stubGlobal('HTMLElement', Field)
  vi.stubGlobal('HTMLTextAreaElement', Field)
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal('window', { setTimeout: vi.fn() })
  focus(null)
})
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals() })

const UNWRITTEN = { why: 'It failed.', heard: '', others: 0 }

function dictating() {
  let status: DictationStatus = 'idle'
  let unwritten: typeof UNWRITTEN | undefined
  const listeners = new Set<() => void>()
  return {
    getState: () => ({ status, unwritten }),
    keep: (failed: typeof UNWRITTEN | undefined) => { unwritten = failed },
    subscribe: (listener: () => void) => { listeners.add(listener); return () => listeners.delete(listener) },
    to: (next: DictationStatus) => { status = next; for (const listener of listeners) listener() },
  }
}
const placeIn = (before: string, after: string) => {
  const place = {
    around: () => ({ before, after, code: false }),
    insert: vi.fn((_text: string, _dictation?: { heard: string; placed?(words: PlacedWords): void }) => true),
    release: vi.fn(),
  }
  return place satisfies DraftPlace
}

describe('the place of a dictation', () => {
  it('is marked as it starts, once, and taken by who has the text', () => {
    const place = placeIn('', '')
    const holdPlace = vi.fn(() => place)
    const controller = dictating()
    const held = followDictation(controller, { holdPlace })
    controller.to('starting')
    controller.to('listening')
    controller.to('stopping')
    expect(holdPlace).toHaveBeenCalledOnce()
    controller.to('idle')
    expect(held.take()).toBe(place)
    vi.runAllTimers()
    expect(place.release).not.toHaveBeenCalled()
    expect(held.take()).toBeNull()
  })

  it('is given up when nobody takes it, and by the next dictation', () => {
    const [first, second] = [placeIn('', ''), placeIn('', '')]
    const holdPlace = vi.fn().mockReturnValueOnce(first).mockReturnValueOnce(second)
    const controller = dictating()
    const held = followDictation(controller, { holdPlace })
    controller.to('starting')
    controller.to('idle')
    controller.to('starting')
    expect(first.release).toHaveBeenCalledOnce()
    vi.runAllTimers()
    // The first one's end takes nothing from the second.
    expect(second.release).not.toHaveBeenCalled()
    controller.to('error')
    vi.runAllTimers()
    expect(second.release).toHaveBeenCalledOnce()
    held.dispose()
  })

  it('waits for the text of a stop in which one sentence failed', () => {
    const place = placeIn('', '')
    const controller = { ...dictating(), lastEndDiscarded: () => false }
    const held = followDictation(controller, { holdPlace: () => place })
    for (const status of ['starting', 'stopping', 'error'] as const) controller.to(status)
    vi.advanceTimersByTime(60_000)
    expect(place.release).not.toHaveBeenCalled()
    expect(held.take()).toBe(place)
  })

  it('waits for it too when the dictation before was thrown away', async () => {
    vi.stubGlobal('window', globalThis)
    let transcript: ((event: unknown) => void) | undefined
    const host = {
      iii: {
        browserId: 'b',
        on: (_: string, run: (event: unknown) => void) => { transcript = run; return () => {} },
        call: async (id: string) => (id.endsWith('start') ? { session_id: 's' } : { text: '' }),
      },
    }
    const controller = createDictationController(host as never)
    const place = placeIn('', '')
    const held = followDictation(controller, { holdPlace: () => place })
    await controller.start()
    await controller.cancel()
    vi.runAllTimers()
    place.release.mockClear()
    await controller.start()
    transcript?.({ session_id: 's', seq: 1, kind: 'error', text: '', segment: 0, timestamp_ms: 0 })
    expect(controller.getState().status).toBe('error')
    vi.advanceTimersByTime(60_000)
    expect(place.release).not.toHaveBeenCalled()
    expect(held.take()).toBe(place)
  })

  it('is given up at once when the dictation is thrown away', () => {
    const place = placeIn('', '')
    const controller = { ...dictating(), lastEndDiscarded: () => true }
    followDictation(controller, { holdPlace: () => place })
    controller.to('starting')
    controller.to('idle')
    vi.advanceTimersByTime(1)
    expect(place.release).toHaveBeenCalledOnce()
  })

  it('is not marked for who types in another field, or on an old console', () => {
    const holdPlace = vi.fn(() => placeIn('', ''))
    const controller = dictating()
    const held = followDictation(controller, { holdPlace })
    focus(new Field(false))
    controller.to('starting')
    expect(holdPlace).not.toHaveBeenCalled()
    controller.to('idle')
    focus(new Field(true))
    controller.to('starting')
    expect(holdPlace).toHaveBeenCalledOnce()
    expect(held.take()).not.toBeNull()

    const old = dictating()
    const none = followDictation(old, {})
    old.to('starting')
    expect(none.take()).toBeNull()
  })
})

describe('a dictation that could not be written', () => {
  const failed = (discarded = false) => {
    const [first, second] = [placeIn('', ''), placeIn('', '')]
    const holdPlace = vi.fn().mockReturnValueOnce(first).mockReturnValueOnce(second)
    const controller = { ...dictating(), lastEndDiscarded: () => discarded }
    const held = followDictation(controller, { holdPlace })
    controller.to('starting')
    controller.keep(UNWRITTEN)
    controller.to('error')
    return { first, second, holdPlace, controller, held }
  }

  it('goes to its own place when it is written again, also much later', () => {
    const { first, holdPlace, controller, held } = failed()
    // `KeptPlaces` has it meanwhile.
    const own = held.take()
    vi.advanceTimersByTime(600_000)
    held.put(own)
    controller.to('stopping')
    controller.to('idle')
    expect(holdPlace).toHaveBeenCalledOnce()
    expect(first.release).not.toHaveBeenCalled()
    expect(held.take()).toBe(first)
  })

  it('leaves its place to a new recording', () => {
    const { first, second, controller, held } = failed()
    controller.to('starting')
    expect(first.release).toHaveBeenCalledOnce()
    expect(held.take()).toBe(second)
  })

  it('gets no place from one that was thrown away', () => {
    const { first, controller, held } = failed(true)
    vi.advanceTimersByTime(1)
    expect(first.release).toHaveBeenCalledOnce()
    controller.to('stopping')
    expect(held.take()).not.toBe(first)
  })
})

describe('the chat of a place', () => {
  it('is the one it was marked in, and any where the console does not say', () => {
    const controller = dictating()
    const place = { ...placeIn('', ''), sessionId: 'one' }
    const held = followDictation(controller, { holdPlace: () => place })
    controller.to('starting')
    expect([held.isIn('one'), held.isIn('two'), held.isIn(null)]).toEqual([true, false, false])

    const older = dictating()
    const silent = followDictation(older, { holdPlace: () => placeIn('', '') })
    older.to('starting')
    expect(silent.isIn('two')).toBe(true)
  })

  it('is nobody\'s when the words are for a field', () => {
    const holdPlace = vi.fn(() => placeIn('', ''))
    const controller = dictating()
    const held = followDictation(controller, { holdPlace }, () => false)
    controller.to('starting')
    expect(holdPlace).not.toHaveBeenCalled()
    expect(held.isHeld()).toBe(false)
  })
})

describe('the text', () => {
  it('goes to its place, fitted, with what was heard', async () => {
    const compose = vi.fn()
    const place = placeIn('Please check ', 'and go home')
    focus(new Field(false))
    expect(await deliverTranscript({ chat: { compose } }, 'The log.', null, undefined, undefined, { place, heard: 'uh the log' })).toBe('composer')
    expect(place.insert).toHaveBeenCalledWith('the log ', { heard: 'uh the log' })
    expect(compose).not.toHaveBeenCalled()
  })

  it('goes to no other chat when its own is gone', async () => {
    const compose = vi.fn()
    const place = placeIn('', '')
    place.insert.mockReturnValue(false)
    expect(await deliverTranscript({ chat: { compose } }, 'The log.', null, undefined, undefined, { place, heard: 'the log' })).toBe('clipboard')
    expect(copied).toHaveBeenCalledWith('The log.')
    expect(compose).not.toHaveBeenCalled()
  })

  it('goes to the end on an old console, as before', async () => {
    const compose = vi.fn()
    expect(await deliverTranscript({ chat: { compose } }, 'The log.', null, undefined, undefined, null)).toBe('composer')
    expect(compose).toHaveBeenCalledWith({ text: 'The log. ' })
  })
})

/** The dictated words in a box, as the console follows them. */
function wordsIn(box: { text: string | null }): PlacedWords & { release: Mock<() => void> } {
  return {
    element: () => new Field(true) as unknown as Element,
    text: () => box.text,
    replace: (next) => {
      if (box.text === null) return false
      box.text = next
      return true
    },
    release: vi.fn<() => void>(),
  }
}

describe('as I said it, in a box that follows the words', () => {
  const said = { text: 'the log ', raw: 'uh the log ' }

  it('gets the words from the box they went to, with what is around them', async () => {
    const box = { text: 'the log ' }
    const words = wordsIn(box)
    const place = placeIn('Please check ', 'and go home')
    place.insert.mockImplementation((_text, dictation) => {
      dictation?.placed?.(words)
      return true
    })
    const placed = vi.fn()
    const onTyped = vi.fn()
    await deliverTranscript({}, 'The log.', null, onTyped, undefined, { place, heard: 'uh the log', placed })
    expect(placed).toHaveBeenCalledWith(words, place.around())
    // Nobody searches the page for them.
    expect(onTyped).not.toHaveBeenCalled()
  })

  it('swaps there and back, and follows an undo', () => {
    const box: { text: string | null } = { text: said.text }
    const asSaid = new AsSaid()
    vi.stubGlobal('window', globalThis)
    asSaid.beginPlaced(said, wordsIn(box))
    asSaid.swap()
    expect([box.text, asSaid.get()?.shown]).toEqual([said.raw, 'raw'])
    box.text = said.text
    vi.advanceTimersByTime(500)
    expect(asSaid.get()?.shown).toBe('text')
    // Undone, and pressed before the next look.
    asSaid.swap()
    box.text = said.text
    asSaid.swap()
    expect([box.text, asSaid.get()?.shown]).toEqual([said.raw, 'raw'])
  })

  it('is over once they were changed, and gives them back', () => {
    const box: { text: string | null } = { text: said.text }
    const words = wordsIn(box)
    const asSaid = new AsSaid()
    vi.stubGlobal('window', globalThis)
    asSaid.beginPlaced(said, words)
    box.text = null
    vi.advanceTimersByTime(500)
    expect(asSaid.get()).toBeNull()
    expect(words.release).toHaveBeenCalledOnce()
    const same = wordsIn({ text: 'the log ' })
    asSaid.beginPlaced({ text: 'the log ', raw: 'the log ' }, same)
    expect([asSaid.get(), same.release.mock.calls.length]).toEqual([null, 1])
  })
})
