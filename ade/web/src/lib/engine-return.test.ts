// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest'
import {
  adeWorkerIds,
  askTwice,
  connectionLostError,
  engineReturned,
  isNotConnected,
  notConnectedError,
  nothingRestarted,
  onConnected,
  onceSaved,
  onEngineReturned,
  setConnectionGone,
} from './engine-return'

const list = (...workers: [name: string | null, id: string][]) =>
  adeWorkerIds({ workers: workers.map(([name, id]) => ({ name, id })) })

describe('nothingRestarted', () => {
  const before = list(['ade', 'a1'], ['harness', 'h1'])

  it('is sure when the ADE kept its connection, whatever others did', () => {
    expect(
      nothingRestarted(before, list(['ade', 'a1'], ['harness', 'h2'])),
    ).toBe(true)
  })

  it.each([
    ['the engine or the ADE was started anew', list(['ade', 'a2'])],
    ['the ADE is not back yet', list(['harness', 'h1'])],
    ['the list says nothing', adeWorkerIds(null)],
  ])('is not when %s', (_, now) => {
    expect(nothingRestarted(before, now)).toBe(false)
  })

  it('is not when nobody knew the ADE before', () => {
    expect(nothingRestarted(list(['harness', 'h1']), before)).toBe(false)
  })

  it('wants every ADE back: which one serves this page is not known', () => {
    const two = list(['ade', 'a1'], ['ade', 'b1'])
    expect(nothingRestarted(two, list(['ade', 'a1'], ['ade', 'b2']))).toBe(
      false,
    )
  })
})

describe('onEngineReturned', () => {
  it('tells everybody, also after one that fails, until they leave', () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {})
    const last = vi.fn()
    const offs = [
      onEngineReturned(() => {
        throw new Error('broken')
      }),
      onEngineReturned(last),
    ]
    engineReturned()
    expect(last).toHaveBeenCalledOnce()
    expect(errors).toHaveBeenCalledOnce()
    for (const off of offs) off()
    engineReturned()
    expect(last).toHaveBeenCalledOnce()
    errors.mockRestore()
  })
})

describe('askTwice', () => {
  it('asks again only when the answer was lost with the connection', async () => {
    const lost = vi.fn().mockRejectedValueOnce(connectionLostError())
    await expect(askTwice(lost.mockResolvedValue('there'))).resolves.toBe(
      'there',
    )
    expect(lost).toHaveBeenCalledTimes(2)

    const refused = vi.fn().mockRejectedValue(new Error('refused'))
    await expect(askTwice(refused)).rejects.toThrow('refused')
    expect(refused).toHaveBeenCalledOnce()
  })
})

it('onceSaved waits while the browser would ask', () => {
  vi.useFakeTimers()
  const ask = (event: Event) => event.preventDefault()
  window.addEventListener('beforeunload', ask)
  const read = vi.fn()
  onceSaved(read)
  onceSaved(read)
  vi.advanceTimersByTime(60_000)
  expect(read).not.toHaveBeenCalled()
  window.removeEventListener('beforeunload', ask)
  vi.advanceTimersByTime(5_000)
  expect(read).toHaveBeenCalledOnce()
  vi.useRealTimers()
})

describe('onConnected', () => {
  it('tells who waits for the connection each time it is there', async () => {
    const early = vi.fn()
    const offs = [onConnected(early)]
    engineReturned()
    expect(early).toHaveBeenCalled()
    early.mockClear()

    // Who comes later hears that it is there already.
    const late = vi.fn()
    offs.push(onConnected(late))
    await Promise.resolve()
    expect(late).toHaveBeenCalledOnce()
    expect(early).not.toHaveBeenCalled()

    // But not while it is gone.
    setConnectionGone(true)
    const waits = vi.fn()
    offs.push(onConnected(waits))
    await Promise.resolve()
    expect(waits).not.toHaveBeenCalled()
    setConnectionGone(false)
    engineReturned()
    expect(waits).toHaveBeenCalledOnce()
    for (const off of offs) off()
  })

  it('knows a call that was never made', () => {
    expect(isNotConnected(notConnectedError())).toBe(true)
    expect(isNotConnected(connectionLostError())).toBe(false)
  })
})
