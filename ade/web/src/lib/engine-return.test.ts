// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest'
import {
  adeWorkerIds,
  askOnReturn,
  askTwice,
  connectionLostError,
  engineReturned,
  isNotConnected,
  notConnectedError,
  nothingRestarted,
  onceSaved,
  onEngineReturned,
  readOnReturn,
  setConnectionGone,
  watchConnectionGone,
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

it('cancels delayed reads on another break and when tracking ends', async () => {
  vi.useFakeTimers()
  const read = vi.fn().mockRejectedValue(new Error('busy'))
  const stop = readOnReturn(read, vi.fn())
  try {
    engineReturned()
    await vi.advanceTimersByTimeAsync(1_000)
    expect(read).toHaveBeenCalledTimes(2)
    setConnectionGone(true)
    setConnectionGone(false)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(read).toHaveBeenCalledTimes(2)
    engineReturned()
    await vi.advanceTimersByTimeAsync(0)
    stop()
    await vi.advanceTimersByTimeAsync(5_000)
    expect(read).toHaveBeenCalledTimes(3)
  } finally {
    stop()
    setConnectionGone(false)
    vi.useRealTimers()
  }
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

it('knows a call that was never made', () => {
  expect(isNotConnected(notConnectedError())).toBe(true)
  expect(isNotConnected(connectionLostError())).toBe(false)
})

it('tells the others of the connection though one of them fails', () => {
  vi.spyOn(console, 'error').mockImplementation(() => {})
  const told = vi.fn()
  const offs = [
    watchConnectionGone(() => {
      throw new Error('broken')
    }),
    watchConnectionGone(told),
  ]
  setConnectionGone(true)
  setConnectionGone(false)
  expect(told).toHaveBeenCalledTimes(2)
  for (const off of offs) off()
})

describe('askOnReturn', () => {
  it('asks again once the connection is back, also before a reload', async () => {
    setConnectionGone(true)
    const ask = vi
      .fn()
      .mockRejectedValueOnce(notConnectedError())
      .mockResolvedValue('saved')
    const answer = askOnReturn(ask)
    await Promise.resolve()
    expect(ask).toHaveBeenCalledOnce()
    // The engine was started anew: nobody calls `engineReturned`.
    setConnectionGone(false)
    expect(await answer).toBe('saved')
  })

  it('does not wait for word where nobody watches the connection', async () => {
    const ask = vi
      .fn()
      .mockRejectedValueOnce(notConnectedError())
      .mockResolvedValue('saved')
    expect(await askOnReturn(ask)).toBe('saved')
  })

  it('gives up on any other error', async () => {
    const ask = vi.fn().mockRejectedValue(new Error('disk full'))
    await expect(askOnReturn(ask)).rejects.toThrow('disk full')
    expect(ask).toHaveBeenCalledOnce()
  })
})
