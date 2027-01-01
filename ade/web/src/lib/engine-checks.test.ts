// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { CloudError, cloud } from './cloud'
import {
  __resetChecksForTests,
  CHECK_AGAIN_AFTER_MS,
  CHECKS_AT_ONCE,
  checkEngines,
  engineStatus,
} from './engine-checks'
import { checkEngine, ENGINE_CHECK_TIMEOUT_MS } from './engine-switch'
import {
  type EngineChoice,
  engineChoice,
  engineChoices,
  removeSavedEngine,
  type SavedEngine,
  upsertSavedEngine,
} from './engines'

vi.mock('./engine-switch', async (original) => ({
  ...(await original<typeof import('./engine-switch')>()),
  checkEngine: vi.fn(),
}))

const answers: ((ok: boolean) => void)[] = []
/** In the list as well: one that isn't there any more is not checked. */
function engine(n: number, more: Partial<SavedEngine> = {}): EngineChoice {
  const saved: SavedEngine = {
    id: `e${n}`,
    name: `Engine ${n}`,
    url: `ws://10.0.0.${n}:49134`,
    addedAt: n,
    ...more,
  }
  upsertSavedEngine(saved)
  return engineChoice(saved)
}
const settle = () => new Promise((resolve) => setTimeout(resolve))

beforeEach(() => {
  localStorage.clear()
  __resetChecksForTests()
  answers.length = 0
  vi.mocked(checkEngine)
    .mockReset()
    .mockImplementation(
      () =>
        new Promise((resolve) =>
          answers.push((ok) =>
            resolve(
              ok
                ? { ok: true, workers: 1 }
                : { ok: false, reason: 'unreachable', message: 'Gone.' },
            ),
          ),
        ),
    )
})
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

it('checks a few at a time, and none waits for a slow one', async () => {
  const all = Array.from({ length: CHECKS_AT_ONCE + 2 }, (_, n) => engine(n))
  void checkEngines(all)
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(CHECKS_AT_ONCE)
  expect(engineStatus(all[5])).toEqual({ phase: 'checking' })
  answers[1](true)
  await settle()
  expect(engineStatus(all[1])).toEqual({ phase: 'reachable' })
  expect(engineStatus(all[0])).toEqual({ phase: 'checking' })
  expect(checkEngine).toHaveBeenCalledTimes(CHECKS_AT_ONCE + 1)
  answers[2](false)
  await settle()
  expect(engineStatus(all[2])).toEqual({
    phase: 'unreachable',
    message: 'Gone.',
  })
  expect(checkEngine).toHaveBeenCalledTimes(CHECKS_AT_ONCE + 2)
})

it('checks the home engine through its own way', async () => {
  void checkEngines([engineChoices()[0]])
  await settle()
  expect(vi.mocked(checkEngine).mock.lastCall?.[0]).toBe('home')
})

it('leaves an engine alone that is off or was checked just now', async () => {
  const now = vi.spyOn(Date, 'now').mockReturnValue(1_000_000)
  void checkEngines([engine(1, { off: true }), engine(2)])
  void checkEngines([engine(2)])
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(1)
  answers[0](true)
  await settle()
  void checkEngines([engine(2)])
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(1)
  void checkEngines([engine(2)], { again: 'now' })
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(2)
  answers[1](true)
  await settle()
  now.mockReturnValue(1_000_000 + CHECK_AGAIN_AFTER_MS)
  void checkEngines([engine(2)])
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(3)
})

it('forgets the answer of an engine whose address changed meanwhile', async () => {
  const before = engine(1)
  void checkEngines([before])
  await settle()
  const after = engine(1, { url: 'ws://10.0.0.9:49134' })
  void checkEngines([after])
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(2)
  answers[1](false)
  await settle()
  answers[0](true)
  await settle()
  expect(engineStatus(after)).toMatchObject({ phase: 'unreachable' })
  expect(engineStatus(before)).toBeUndefined()
})

it('drops what has not started when the person leaves, and starts it again', async () => {
  const all = Array.from({ length: CHECKS_AT_ONCE + 1 }, (_, n) => engine(n))
  const last = all[CHECKS_AT_ONCE]
  const leaving = new AbortController()
  void checkEngines(all, { signal: leaving.signal })
  await settle()
  leaving.abort()
  answers[0](true)
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(CHECKS_AT_ONCE)
  expect(engineStatus(last)).toBeUndefined()
  void checkEngines([last])
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(CHECKS_AT_ONCE + 1)
})

it('says what a browser never opens without trying it', async () => {
  const original = window.location
  Object.defineProperty(window, 'location', {
    configurable: true,
    value: { ...original, protocol: 'https:' },
  })
  try {
    await checkEngines([engine(1)])
    expect(engineStatus(engine(1))).toMatchObject({ phase: 'insecure' })
    expect(checkEngine).not.toHaveBeenCalled()
  } finally {
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: original,
    })
  }
})

it('asks iii Cloud first whether its computer is up', async () => {
  const computer = engine(1, {
    url: 'wss://ada.iii.cloud/_iii/ws',
    cloud: { team: 't', computer: 'c' },
  })
  const read = vi.spyOn(cloud, 'computer')
  read.mockResolvedValue({ state: 'stopped' } as never)
  await checkEngines([computer])
  expect(engineStatus(computer)).toEqual({ phase: 'down', label: 'Stopped' })
  read.mockRejectedValue(new CloudError(404, 'NOT_FOUND', 'No.'))
  await checkEngines([computer], { again: 'now' })
  expect(engineStatus(computer)).toMatchObject({ phase: 'gone' })
  read.mockRejectedValue(new CloudError(401, 'UNAUTHORIZED', 'Sign in.'))
  await checkEngines([computer], { again: 'now' })
  expect(engineStatus(computer)).toEqual({
    phase: 'unknown',
    message: 'Sign in.',
  })
  expect(checkEngine).not.toHaveBeenCalled()
})

it('never contacts an engine that goes off or away while it waits', async () => {
  const all = Array.from({ length: CHECKS_AT_ONCE + 2 }, (_, n) => engine(n))
  void checkEngines(all)
  await settle()
  engine(CHECKS_AT_ONCE, { off: true })
  removeSavedEngine(all[CHECKS_AT_ONCE + 1].id)
  answers[0](true)
  answers[1](true)
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(CHECKS_AT_ONCE)
  expect(engineStatus(all[CHECKS_AT_ONCE])).toBeUndefined()
})

it('keeps what was wrong in view while it looks again', async () => {
  const one = engine(1)
  void checkEngines([one])
  await settle()
  answers[0](false)
  await settle()
  const again = checkEngines([one], { again: 'now' })
  expect(engineStatus(one)).toEqual({
    phase: 'checking',
    before: { phase: 'unreachable', message: 'Gone.' },
  })
  // A second look waits for the first.
  const both = checkEngines([one], { again: 'now' })
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(2)
  answers[1](true)
  await Promise.all([again, both])
  expect(engineStatus(one)).toEqual({ phase: 'reachable' })
})

it('leaves known engines alone when the list changes', async () => {
  const now = vi.spyOn(Date, 'now').mockReturnValue(1_000_000)
  void checkEngines([engine(1)])
  await settle()
  answers[0](true)
  await settle()
  now.mockReturnValue(9_000_000)
  void checkEngines([engine(1, { name: 'Renamed', pinned: true }), engine(2)], {
    again: 'never',
  })
  await settle()
  expect(vi.mocked(checkEngine).mock.lastCall?.[0]).toMatchObject({ id: 'e2' })
  expect(checkEngine).toHaveBeenCalledTimes(2)
})

it('gives the reason of a computer that failed', async () => {
  const computer = engine(1, {
    url: 'wss://ada.iii.cloud/_iii/ws',
    cloud: { team: 't', computer: 'c' },
  })
  vi.spyOn(cloud, 'computer').mockResolvedValue({
    state: 'failed',
    failure: { message: 'No room.' },
  } as never)
  await checkEngines([computer])
  expect(engineStatus(computer)).toEqual({
    phase: 'broken',
    message: 'No room.',
  })
})

it('gives a silent iii Cloud no longer than an engine', async () => {
  vi.useFakeTimers()
  const computer = engine(1, {
    url: 'wss://ada.iii.cloud/_iii/ws',
    cloud: { team: 't', computer: 'c' },
  })
  const read = vi
    .spyOn(cloud, 'computer')
    .mockReturnValue(new Promise(() => {}))
  const done = checkEngines([computer])
  await vi.advanceTimersByTimeAsync(ENGINE_CHECK_TIMEOUT_MS)
  await done
  expect(engineStatus(computer)).toMatchObject({ phase: 'unknown' })
  // Its request ends with it, and frees the place for real.
  expect(read.mock.lastCall?.[2]?.aborted).toBe(true)
  expect(checkEngine).not.toHaveBeenCalled()
})
