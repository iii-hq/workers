/**
 * The part of IndexedDB that `store.ts` uses, in memory, for tests: requests
 * answer in order, a transaction ends once nothing is left to answer, and a
 * failed one leaves nothing behind.
 */

type Rows = Map<string, unknown>

export interface MemoryIndexedDb {
  factory: IDBFactory
  /** Everything stored, by store and key. */
  dump(): Record<string, Record<string, unknown>>
  /** From now on every write fails, as on a full disk. */
  fill(): void
}

export function memoryIndexedDb(): MemoryIndexedDb {
  let stores = new Map<string, Rows>()
  const keyPaths = new Map<string, string>()
  let full = false
  const open = new Set<{ onversionchange: (() => void) | null }>()
  // One transaction at a time, as for two that write the same stores.
  let queue: Promise<unknown> = Promise.resolve()

  const transaction = () => {
    // Filled when its turn comes: it sees what the ones before it wrote.
    let work = new Map<string, Rows>()
    const jobs: (() => void)[] = []
    const self = {
      error: null as Error | null,
      oncomplete: null as (() => void) | null,
      onabort: null as (() => void) | null,
      objectStore: (name: string) => {
        const rows = () => work.get(name) as Rows
        const ask = (act: () => unknown) => {
          const request = {
            result: undefined as unknown,
            error: null,
            onsuccess: null as (() => void) | null,
            onerror: null as (() => void) | null,
          }
          jobs.push(() => {
            request.result = act()
            request.onsuccess?.()
          })
          return request
        }
        return {
          get: (key: string) => ask(() => structuredClone(rows().get(key))),
          getAll: () => ask(() => structuredClone([...rows().values()])),
          getAllKeys: () => ask(() => [...rows().keys()]),
          delete: (key: string) => ask(() => rows().delete(key)),
          clear: () => ask(() => rows().clear()),
          put: (value: Record<string, unknown>, key?: string) => {
            const copy = structuredClone(value)
            return ask(() => {
              if (full) self.error = new Error('QuotaExceededError')
              const path = keyPaths.get(name)
              rows().set(String(path ? copy[path] : key), copy)
            })
          },
        }
      },
    }
    const run = async () => {
      work = new Map([...stores].map(([name, kept]) => [name, new Map(kept)]))
      // Long enough for the caller to ask for its next request.
      for (let idle = 0; idle < 20; idle += 1) {
        await Promise.resolve()
        const job = jobs.shift()
        if (!job) continue
        idle = 0
        job()
      }
      if (self.error) return self.onabort?.()
      stores = work
      self.oncomplete?.()
    }
    const before = queue
    queue = before.then(run)
    return self
  }

  const factory = {
    open: () => {
      const request = {
        result: undefined as unknown,
        error: null,
        onupgradeneeded: null as (() => void) | null,
        onsuccess: null as (() => void) | null,
        onerror: null as (() => void) | null,
        onblocked: null as (() => void) | null,
      }
      const connection = {
        onversionchange: null as (() => void) | null,
        objectStoreNames: { contains: (name: string) => stores.has(name) },
        createObjectStore: (name: string, options?: { keyPath?: string }) => {
          stores.set(name, new Map())
          if (options?.keyPath) keyPaths.set(name, options.keyPath)
        },
        close: () => open.delete(connection),
        transaction: () => {
          if (!open.has(connection)) throw new Error('InvalidStateError')
          return transaction()
        },
      }
      request.result = connection
      queueMicrotask(() => {
        open.add(connection)
        if (stores.size === 0) request.onupgradeneeded?.()
        request.onsuccess?.()
      })
      return request
    },
    deleteDatabase: () => {
      const request = { onsuccess: null as (() => void) | null }
      for (const connection of open) connection.onversionchange?.()
      queue = queue.then(() => {
        stores = new Map()
        request.onsuccess?.()
      })
      return request
    },
  }

  return {
    factory: factory as unknown as IDBFactory,
    dump: () =>
      Object.fromEntries(
        [...stores].map(([name, rows]) => [name, Object.fromEntries(rows)]),
      ),
    fill: () => {
      full = true
    },
  }
}
