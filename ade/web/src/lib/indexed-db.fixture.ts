/**
 * As much of IndexedDB as the stash uses: one store by `id`, one transaction
 * after the other, and an abort that leaves nothing behind.
 */
export function fakeIndexedDb(): IDBFactory {
  type Rows = Map<string, { id: string }>
  interface Request {
    result?: unknown
    onsuccess?: () => void
    onupgradeneeded?: () => void
  }
  const databases = new Map<string, Rows>()
  let line = Promise.resolve()

  const transaction = (name: string) => {
    const waiting: (() => void)[] = []
    const ask = (work: (rows: Rows) => unknown) => {
      const request: Request = {}
      waiting.push(() => {
        request.result = work(databases.get(name) as Rows)
        request.onsuccess?.()
      })
      return request
    }
    let aborted = false
    const self = {
      error: null,
      oncomplete: () => {},
      onabort: () => {},
      abort: () => {
        aborted = true
      },
      objectStore: () => ({
        count: () => ask((rows) => rows.size),
        get: (id: string) => ask((rows) => rows.get(id)),
        getAll: () => ask((rows) => [...rows.values()]),
        add: (row: { id: string }) => ask((rows) => rows.set(row.id, row)),
        put: (row: { id: string }) => ask((rows) => rows.set(row.id, row)),
        delete: (id: string) => ask((rows) => rows.delete(id)),
      }),
    }
    line = line.then(() => {
      const before = new Map(databases.get(name))
      while (waiting.length > 0 && !aborted) waiting.shift()?.()
      if (!aborted) return self.oncomplete()
      databases.set(name, before)
      self.onabort()
    })
    return self
  }

  const open = (name: string) => {
    const request: Request = {
      result: {
        createObjectStore: () => {},
        close: () => {},
        transaction: () => transaction(name),
      },
    }
    queueMicrotask(() => {
      if (!databases.has(name)) {
        databases.set(name, new Map())
        request.onupgradeneeded?.()
      }
      request.onsuccess?.()
    })
    return request
  }
  return { open } as unknown as IDBFactory
}
