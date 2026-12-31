import { describe, expect, it } from 'vitest'
import type { ConsoleConfigValue } from '@/lib/console-config'
import { SerializedConfigWriter } from './serialized-config-writer'

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void
  const promise = new Promise<T>((next) => {
    resolve = next
  })
  return { promise, resolve }
}

function numeric(value: ConsoleConfigValue, key: string): number {
  const candidate = value[key]
  return typeof candidate === 'number' ? candidate : 0
}

describe('SerializedConfigWriter', () => {
  it('serializes writes, rebases each transform, and never publishes an older optimistic state', async () => {
    let cache: ConsoleConfigValue = { count: 0, external: 'initial' }
    let remote: ConsoleConfigValue = { ...cache }
    let readCount = 0
    let writeCount = 0
    let activeWrites = 0
    let maxActiveWrites = 0
    const publishedCounts: number[] = []
    const firstWriteStarted = deferred<void>()
    const releaseFirstWrite = deferred<void>()

    const writer = new SerializedConfigWriter({
      readRemote: async () => {
        readCount += 1
        // Simulate another config writer landing between our two commits.
        return readCount === 2
          ? { ...remote, external: 'fresh' }
          : { ...remote }
      },
      writeRemote: async (value) => {
        writeCount += 1
        activeWrites += 1
        maxActiveWrites = Math.max(maxActiveWrites, activeWrites)
        if (writeCount === 1) {
          firstWriteStarted.resolve()
          await releaseFirstWrite.promise
        }
        remote = { ...value }
        activeWrites -= 1
      },
      readCached: () => cache,
      publish: (value) => {
        cache = value
        publishedCounts.push(numeric(value, 'count'))
      },
    })

    const increment = (value: ConsoleConfigValue) => ({
      ...value,
      count: numeric(value, 'count') + 1,
    })
    cache = writer.enqueue(increment)
    cache = writer.enqueue(increment)

    await firstWriteStarted.promise
    expect(numeric(cache, 'count')).toBe(2)
    expect(writeCount).toBe(1)

    releaseFirstWrite.resolve()
    await writer.whenIdle()

    expect(maxActiveWrites).toBe(1)
    expect(readCount).toBe(2)
    expect(writeCount).toBe(2)
    expect(remote).toMatchObject({ count: 2, external: 'fresh' })
    // The first ACK is count=1, but the second pending transform is replayed
    // before it reaches the cache, so the visible state never rolls back.
    expect(publishedCounts).toEqual([2, 2])
  })

  it('ignores a query response that started before a newer optimistic write', async () => {
    let cache: ConsoleConfigValue = { count: 0 }
    let remote: ConsoleConfigValue = { count: 0 }
    let readCount = 0
    const staleQuery = deferred<ConsoleConfigValue | null>()

    const writer = new SerializedConfigWriter({
      readRemote: async () => {
        readCount += 1
        if (readCount === 1) return staleQuery.promise
        return { ...remote }
      },
      writeRemote: async (value) => {
        remote = { ...value }
      },
      readCached: () => cache,
      publish: (value) => {
        cache = value
      },
    })

    const queryResult = writer.readForQuery()
    cache = writer.enqueue((value) => ({
      ...value,
      count: numeric(value, 'count') + 1,
    }))
    await writer.whenIdle()

    staleQuery.resolve({ count: 0 })

    await expect(queryResult).resolves.toMatchObject({ count: 1 })
    expect(cache).toMatchObject({ count: 1 })
    expect(remote).toMatchObject({ count: 1 })
  })

  it('re-applies a change on a fresh read when another writer got there first', async () => {
    // A store that refuses a write computed from an older revision.
    let remote: ConsoleConfigValue = { revision: 1, tabs: 1 }
    let reads = 0
    let writes = 0
    let failures = 0
    let cache: ConsoleConfigValue = { ...remote }
    const conflict = { code: 'CONFLICT' }
    const writer = new SerializedConfigWriter({
      readRemote: async () => {
        reads += 1
        return { ...remote }
      },
      writeRemote: async (value, base) => {
        writes += 1
        // An agent's open lands between the first read and its write.
        if (writes === 1) remote = { ...remote, opened: true, revision: 2 }
        if (base.revision !== remote.revision) throw conflict
        remote = { ...value, revision: numeric(remote, 'revision') + 1 }
      },
      readCached: () => cache,
      publish: (value) => {
        cache = value
      },
      onCommitError: () => {
        failures += 1
      },
      retryOn: (error) => error === conflict,
    })

    cache = writer.enqueue((value) => ({
      ...value,
      tabs: numeric(value, 'tabs') + 1,
    }))
    await writer.whenIdle()

    expect([reads, writes, failures]).toEqual([2, 2, 0])
    expect(remote).toEqual({ revision: 3, tabs: 2, opened: true })
    expect(cache).toMatchObject({ tabs: 2, opened: true })
  })

  it('stops after three conflicting writes and never retries other failures', async () => {
    let writes = 0
    let failures = 0
    let cache: ConsoleConfigValue = {}
    const conflict = { code: 'CONFLICT' }
    let failWith: unknown = conflict
    const writer = new SerializedConfigWriter({
      readRemote: async () => ({}),
      writeRemote: async () => {
        writes += 1
        throw failWith
      },
      readCached: () => cache,
      publish: (value) => {
        cache = value
      },
      onCommitError: () => {
        failures += 1
      },
      retryOn: (error) => error === conflict,
    })

    writer.enqueue((value) => ({ ...value, tabs: 1 }))
    await writer.whenIdle()
    expect([writes, failures]).toEqual([3, 1])

    failWith = new Error('disk full')
    writer.enqueue((value) => ({ ...value, tabs: 2 }))
    await writer.whenIdle()
    expect([writes, failures]).toEqual([4, 2])
  })

  it('reports a failed write, after which a read shows the server copy', async () => {
    let cache: ConsoleConfigValue = { count: 0 }
    let failures = 0

    const writer = new SerializedConfigWriter({
      readRemote: async () => ({ count: 0 }),
      writeRemote: async () => {
        throw new Error('disk full')
      },
      readCached: () => cache,
      publish: (value) => {
        cache = value
      },
      onCommitError: () => {
        failures += 1
      },
    })

    cache = writer.enqueue((value) => ({
      ...value,
      count: numeric(value, 'count') + 1,
    }))
    expect(cache).toMatchObject({ count: 1 })
    await writer.whenIdle()

    expect(failures).toBe(1)
    await expect(writer.readForQuery()).resolves.toMatchObject({ count: 0 })
  })
})

describe('SerializedConfigWriter while the store is away', () => {
  const away = (cached: ConsoleConfigValue | undefined) => {
    const written: ConsoleConfigValue[] = []
    let failures = 0
    const writer = new SerializedConfigWriter({
      readRemote: async () => null,
      writeRemote: async (value) => {
        written.push(value)
      },
      readCached: () => cached,
      publish: () => {},
      onCommitError: () => {
        failures += 1
      },
    })
    return { writer, written, failures: () => failures }
  }

  it('writes nothing: the change alone would replace the whole document', async () => {
    const { writer, written, failures } = away({ views: ['a'], port: 1 })
    writer.enqueue((value) => ({ ...value, views: ['b'] }))
    await writer.whenIdle()
    expect(written).toEqual([])
    expect(failures()).toBe(1)
  })

  it.each([[{ port: 1 }], [undefined]])(
    'fails the read, so that the query keeps %j and tries again',
    async (held) => {
      await expect(away(held).writer.readForQuery()).rejects.toThrow(
        'The store did not answer.',
      )
    },
  )

  it('fails a read that a change crossed, too', async () => {
    const { writer } = away({ port: 1 })
    const read = writer.readForQuery()
    writer.enqueue((value) => ({ ...value, port: 2 }))
    await expect(read).rejects.toThrow('The store did not answer.')
  })
})
