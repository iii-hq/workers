import { afterEach, describe, expect, it, vi } from 'vitest'
import type { StatusChangedEvent } from '@/lib/sessions/types'
import {
  __resetCompletionBellForTests,
  leaveBellToNotices,
  playBellIfReady,
  ringForCompletionEvent,
  shouldRingCompletionBell,
} from './completion-bell'

const CLAIMS_KEY = 'iii-completion-bell-claims'

type MutableRequest = {
  result?: unknown
  error: DOMException | null
  onsuccess: ((event: Event) => void) | null
  onerror: ((event: Event) => void) | null
  onupgradeneeded?: ((event: IDBVersionChangeEvent) => void) | null
  onblocked?: ((event: Event) => void) | null
}

function memoryStorage(): Storage {
  const entries = new Map<string, string>()
  return {
    get length() {
      return entries.size
    },
    clear: () => entries.clear(),
    getItem: (key) => entries.get(key) ?? null,
    key: (index) => [...entries.keys()][index] ?? null,
    removeItem: (key) => entries.delete(key),
    setItem: (key, value) => entries.set(key, value),
  }
}

class FakeBroadcastChannel {
  static instances = new Set<FakeBroadcastChannel>()
  onmessage: ((event: MessageEvent) => void) | null = null

  constructor(readonly name: string) {
    FakeBroadcastChannel.instances.add(this)
  }

  postMessage(data: unknown): void {
    for (const channel of FakeBroadcastChannel.instances) {
      if (channel !== this && channel.name === this.name) {
        channel.onmessage?.({ data } as MessageEvent)
      }
    }
  }

  close(): void {
    FakeBroadcastChannel.instances.delete(this)
  }
}

function fakeIndexedDb(): IDBFactory {
  const records = new Map<string, unknown>()
  const jobs: Array<() => void> = []
  let busy = false
  let storeCreated = false

  const pump = () => {
    if (busy) return
    const job = jobs.shift()
    if (!job) return
    busy = true
    queueMicrotask(() => {
      job()
      busy = false
      pump()
    })
  }

  const database = {
    objectStoreNames: { contains: () => storeCreated },
    createObjectStore: () => {
      storeCreated = true
      return {} as IDBObjectStore
    },
    close: () => undefined,
    transaction: () => {
      const transaction = {
        error: null,
        oncomplete: null as ((event: Event) => void) | null,
        onabort: null as ((event: Event) => void) | null,
        objectStore: () => {
          const store = {
            get: (key: IDBValidKey) => {
              const request: MutableRequest = {
                error: null,
                onsuccess: null,
                onerror: null,
              }
              jobs.push(() => {
                request.result = records.get(String(key))
                request.onsuccess?.(new Event('success'))
                transaction.oncomplete?.(new Event('complete'))
              })
              pump()
              return request as unknown as IDBRequest
            },
            put: (value: { eventKey: string }) => {
              records.set(value.eventKey, value)
              return {} as IDBRequest
            },
            delete: (key: IDBValidKey) => {
              records.delete(String(key))
              return {} as IDBRequest
            },
          }
          return store as unknown as IDBObjectStore
        },
      }
      return transaction as unknown as IDBTransaction
    },
  }

  return {
    open: () => {
      const request: MutableRequest = {
        result: database,
        error: null,
        onsuccess: null,
        onerror: null,
        onupgradeneeded: null,
        onblocked: null,
      }
      queueMicrotask(() => {
        if (!storeCreated) {
          request.onupgradeneeded?.({} as IDBVersionChangeEvent)
        }
        request.onsuccess?.(new Event('success'))
      })
      return request as unknown as IDBOpenDBRequest
    },
  } as unknown as IDBFactory
}

function fakeAudioContext(
  resumeOutcomes: Array<'success' | 'failure'>,
  onToneStart: () => void = () => undefined,
): {
  constructor: new () => AudioContext
  stats: { resumes: number; tones: number }
} {
  const stats = { resumes: 0, tones: 0 }
  class Context {
    state: AudioContextState = 'suspended'
    currentTime = 0
    destination = {} as AudioDestinationNode

    async resume(): Promise<void> {
      const outcome = resumeOutcomes[stats.resumes] ?? 'success'
      stats.resumes += 1
      if (outcome === 'failure') throw new Error('audio blocked')
      this.state = 'running'
    }

    createOscillator(): OscillatorNode {
      return {
        frequency: { setValueAtTime: () => undefined },
        connect: () => undefined,
        start: () => {
          stats.tones += 1
          onToneStart()
        },
        stop: () => undefined,
      } as unknown as OscillatorNode
    }

    createGain(): GainNode {
      return {
        gain: {
          setValueAtTime: () => undefined,
          exponentialRampToValueAtTime: () => undefined,
        },
        connect: () => undefined,
      } as unknown as GainNode
    }
  }

  return { constructor: Context as unknown as new () => AudioContext, stats }
}

function ringableConversation() {
  return { status: 'working' as const, hierarchyResolved: true }
}

afterEach(() => {
  __resetCompletionBellForTests()
  FakeBroadcastChannel.instances.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

function statusEvent(
  status: StatusChangedEvent['status'],
  overrides: Partial<StatusChangedEvent> = {},
): StatusChangedEvent {
  return {
    session_id: 'session-1',
    previous_status: 'working',
    status,
    timestamp: 1_000,
    ...overrides,
  }
}

describe('shouldRingCompletionBell', () => {
  it.each(['done', 'error'] as const)(
    'rings for a top-level working → %s transition',
    (status) => {
      expect(
        shouldRingCompletionBell(statusEvent(status), {
          status: 'working',
          hierarchyResolved: true,
        }),
      ).toBe(true)
    },
  )

  it('does not ring for state hydration or duplicate terminal events', () => {
    expect(
      shouldRingCompletionBell(
        statusEvent('done', { previous_status: 'done' }),
        { status: 'done' },
      ),
    ).toBe(false)
  })

  it('does not ring when a child finishes before hierarchy metadata resolves', () => {
    expect(
      shouldRingCompletionBell(statusEvent('done'), {
        status: 'working',
        hierarchyResolved: false,
      }),
    ).toBe(false)
  })

  it('does not ring for known child sessions', () => {
    expect(
      shouldRingCompletionBell(statusEvent('done'), {
        parentId: 'parent',
        hierarchyResolved: true,
        status: 'working',
      }),
    ).toBe(false)
    expect(
      shouldRingCompletionBell(statusEvent('done'), {
        depth: 1,
        hierarchyResolved: true,
        status: 'working',
      }),
    ).toBe(false)
  })

  it('does not ring for a delayed event older than the current status', () => {
    expect(
      shouldRingCompletionBell(statusEvent('done'), {
        status: 'working',
        hierarchyResolved: true,
        serverStatusUpdatedAt: 2_000,
      }),
    ).toBe(false)
  })

  it('does not ring for a user-stopped turn', () => {
    expect(
      shouldRingCompletionBell(
        statusEvent('done', { status_reason: 'stopped' }),
        { status: 'working', hierarchyResolved: true },
      ),
    ).toBe(false)
  })

  it('does not ring after the local conversation is already terminal', () => {
    expect(
      shouldRingCompletionBell(statusEvent('done'), { status: 'done' }),
    ).toBe(false)
  })

  it('does not ring for a session that is not known locally', () => {
    expect(shouldRingCompletionBell(statusEvent('done'), undefined)).toBe(false)
  })
})

describe('ringForCompletionEvent cross-tab claims', () => {
  it('holds the Web Lock through playback and claims only after success', async () => {
    const storage = memoryStorage()
    const held = new Set<string>()
    let tones = 0
    const audio = fakeAudioContext(['success'], () => {
      expect(held.size).toBe(1)
      tones += 1
      if (tones === 1) throw new Error('no sound came out')
    })
    vi.stubGlobal('window', { AudioContext: audio.constructor })
    vi.stubGlobal('localStorage', storage)
    vi.stubGlobal('navigator', {
      locks: {
        request: async (name: string, callback: () => Promise<boolean>) => {
          expect(held.has(name)).toBe(false)
          held.add(name)
          try {
            return await callback()
          } finally {
            held.delete(name)
          }
        },
      },
    })
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)

    const event = statusEvent('done')
    await expect(
      ringForCompletionEvent(event, ringableConversation()),
    ).resolves.toBe(false)
    expect(storage.getItem(CLAIMS_KEY)).toBeNull()

    await expect(
      ringForCompletionEvent(event, ringableConversation()),
    ).resolves.toBe(true)
    expect(storage.getItem(CLAIMS_KEY)).toContain(event.session_id)
    expect(audio.stats).toEqual({ resumes: 1, tones: 3 })
  })

  it('uses one atomic IndexedDB reservation when Web Locks are unavailable', async () => {
    const audio = fakeAudioContext(['success'])
    vi.stubGlobal('window', { AudioContext: audio.constructor })
    vi.stubGlobal('localStorage', memoryStorage())
    vi.stubGlobal('navigator', {})
    vi.stubGlobal('indexedDB', fakeIndexedDb())
    vi.stubGlobal(
      'BroadcastChannel',
      FakeBroadcastChannel as unknown as typeof BroadcastChannel,
    )

    const event = statusEvent('done')
    const results = await Promise.all([
      ringForCompletionEvent(event, ringableConversation()),
      ringForCompletionEvent(event, ringableConversation()),
    ])

    expect(results.sort()).toEqual([false, true])
    expect(audio.stats).toEqual({ resumes: 1, tones: 2 })
  })

  it('releases a failed IndexedDB reservation for another playable tab', async () => {
    let tones = 0
    const audio = fakeAudioContext(['success'], () => {
      tones += 1
      if (tones === 1) throw new Error('no sound came out')
    })
    vi.stubGlobal('window', { AudioContext: audio.constructor })
    vi.stubGlobal('localStorage', memoryStorage())
    vi.stubGlobal('navigator', {})
    vi.stubGlobal('indexedDB', fakeIndexedDb())
    vi.stubGlobal(
      'BroadcastChannel',
      FakeBroadcastChannel as unknown as typeof BroadcastChannel,
    )
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)

    const event = statusEvent('error')
    const results = await Promise.all([
      ringForCompletionEvent(event, ringableConversation()),
      ringForCompletionEvent(event, ringableConversation()),
    ])

    // The one whose sound failed, and the one that waited for it.
    expect(results.sort()).toEqual([false, true])
    expect(audio.stats).toEqual({ resumes: 1, tones: 3 })
  })
})

describe('a tab nobody has clicked in yet', () => {
  /** The browser keeps `resume()` waiting for the first click. */
  function silentUntilClicked() {
    const audio = fakeAudioContext([])
    let click = () => {}
    const clicked = new Promise<void>((resolve) => {
      click = resolve
    })
    class Context extends (audio.constructor as unknown as {
      new (): { resume(): Promise<void> }
    }) {
      async resume() {
        await clicked
        await super.resume()
      }
    }
    return { constructor: Context, stats: audio.stats, click }
  }

  /** One browser: its tabs share the claims and the locks, first come first served. */
  function browser() {
    const queues = new Map<string, Promise<unknown>>()
    vi.stubGlobal('localStorage', memoryStorage())
    vi.stubGlobal('navigator', {
      locks: {
        request: (name: string, callback: () => Promise<boolean>) => {
          const turn = (queues.get(name) ?? Promise.resolve()).then(callback)
          queues.set(
            name,
            turn.catch(() => {}),
          )
          return turn
        },
      },
    })
    return async (audio: { constructor: unknown }) => {
      vi.resetModules()
      const tab = await import('./completion-bell')
      return (event: StatusChangedEvent) => {
        vi.stubGlobal('window', { AudioContext: audio.constructor })
        return tab.ringForCompletionEvent(event, ringableConversation())
      }
    }
  }

  it('keeps no other tab from ringing, and rings no second time once clicked', async () => {
    const openTab = browser()
    const waiting = silentUntilClicked()
    const ready = fakeAudioContext(['success'])
    const [first, second] = [await openTab(waiting), await openTab(ready)]

    const event = statusEvent('done')
    const fromFirst = first(event)
    // The first has got as far as it gets without a click.
    await new Promise((resolve) => setTimeout(resolve))
    const heldUp = new Promise((resolve) => setTimeout(resolve, 200, 'held up'))
    await expect(Promise.race([second(event), heldUp])).resolves.toBe(true)
    expect(ready.stats.tones).toBe(2)

    waiting.click()
    await expect(fromFirst).resolves.toBe(false)
    expect(waiting.stats.tones).toBe(0)
  })

  it('leaves the bell to notices if the harness answered before the click', async () => {
    const waiting = silentUntilClicked()
    vi.stubGlobal('window', { AudioContext: waiting.constructor })
    vi.stubGlobal('localStorage', memoryStorage())
    const result = ringForCompletionEvent(
      statusEvent('done'),
      ringableConversation(),
    )
    leaveBellToNotices(true)
    waiting.click()
    await expect(result).resolves.toBe(false)
    expect(waiting.stats.tones).toBe(0)
  })

  it('stays silent about what is long over by its first click', async () => {
    vi.useFakeTimers()
    try {
      const waiting = silentUntilClicked()
      const ring = await browser()(waiting)
      const result = ring(statusEvent('done'))
      await vi.advanceTimersByTimeAsync(60_000)
      waiting.click()
      await expect(result).resolves.toBe(false)
      expect(waiting.stats.tones).toBe(0)
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('playBellIfReady', () => {
  it('gives up in a window nobody has clicked in, and does not ring later', async () => {
    vi.useFakeTimers()
    let resumed = () => {}
    const createOscillator = vi.fn()
    class Silent {
      state = 'suspended'
      createOscillator = createOscillator
      resume = () =>
        new Promise<void>((resolve) => {
          resumed = resolve
        })
    }
    vi.stubGlobal('window', { AudioContext: Silent })
    const rang = playBellIfReady('completed')
    await vi.advanceTimersByTimeAsync(500)
    expect(await rang).toBe(false)
    resumed()
    await vi.advanceTimersByTimeAsync(0)
    expect(createOscillator).not.toHaveBeenCalled()
    vi.useRealTimers()
  })
})
