import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'

/** As much of IndexedDB as the store uses: one object store, real ordering. */
function fakeIndexedDb(rows: Map<string, Record<string, unknown>>) {
  const request = <T>(result: T, after?: () => void) => {
    const r = { result, onsuccess: null as null | (() => void) }
    queueMicrotask(() => {
      r.onsuccess?.()
      after?.()
    })
    return r
  }
  return {
    open: () => {
      const store = {
        getAllKeys: ([chat]: [string]) =>
          request(
            [...rows.values()]
              .filter((row) => row.chat === chat)
              .map((row) => [row.chat, row.id]),
          ),
        getAll: ([chat]: [string]) =>
          request([...rows.values()].filter((row) => row.chat === chat)),
        put: (row: Record<string, unknown>) =>
          rows.set(`${row.chat}/${row.id}`, row),
        delete: ([chat, id]: [string, string]) => rows.delete(`${chat}/${id}`),
      }
      const database = {
        close: () => {},
        transaction: () => {
          const tx = {
            objectStore: () => store,
            oncomplete: null as null | (() => void),
          }
          setTimeout(() => tx.oncomplete?.(), 1)
          return tx
        },
      }
      return request(database)
    },
  }
}

const rows = new Map<string, Record<string, unknown>>()
const chip = (id: string): Attachment => ({
  id,
  name: `${id}.txt`,
  size: 1,
  type: 'text/plain',
  file: new File([id], `${id}.txt`),
})

let store: typeof import('./unsent-files')
beforeEach(async () => {
  rows.clear()
  vi.resetModules()
  vi.stubGlobal('indexedDB', fakeIndexedDb(rows))
  vi.stubGlobal('IDBKeyRange', { bound: (from: unknown) => from })
  store = await import('./unsent-files')
})

describe('the files of unsent chats', () => {
  it('holds exactly the files a chat has now, whatever came quickly before', async () => {
    const [a, b] = [chip('a'), chip('b')]
    void store.keepUnsentFiles('chat', [a])
    void store.keepUnsentFiles('chat', [])
    await store.keepUnsentFiles('chat', [a, b])
    expect([...rows.keys()].sort()).toEqual(['chat/a', 'chat/b'])
    expect(store.isKept(a)).toBe(true)
    await store.keepUnsentFiles('chat', [b])
    expect([...rows.keys()]).toEqual(['chat/b'])
    expect(store.isKept(a)).toBe(false)
  })

  it('never calls a file kept whose bytes it does not have', async () => {
    const { file: _file, ...named } = chip('gone')
    expect(await store.keepUnsentFiles('chat', [named])).toBe(false)
    expect(store.isKept(named)).toBe(false)
  })

  it('gives a send the bytes it lacks, and names what is lost', async () => {
    const a = chip('a')
    await store.keepUnsentFiles('chat', [a])
    const { file: _file, ...named } = a
    const read = await store.withBytes('chat', [
      named,
      { id: 'x', name: 'x.txt', size: 1, type: 'text/plain' },
    ])
    expect(read.attachments[0].file).toBe(a.file)
    expect(read.lost).toEqual(['x.txt'])
  })

  it('says it could not read rather than that nothing was there', async () => {
    vi.stubGlobal('indexedDB', undefined)
    expect(await store.loadUnsentFiles('chat')).toBeNull()
    expect(await store.keepUnsentFiles('chat', [chip('a')])).toBe(false)
  })
})
