// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { fakeIndexedDb } from './indexed-db.fixture'
import {
  MAX_STASHED,
  putBackStashed,
  type StashedPrompt,
  StashFullError,
  type StashList,
  settleStashed,
  stashPrompt,
  takeStashed,
  usePromptStash,
} from './prompt-stash'

let root: Root
let list: StashList
function Probe() {
  list = usePromptStash()
  return null
}
const mount = () =>
  act(async () => {
    root = createRoot(document.createElement('div'))
    root.render(createElement(Probe))
  })
const settled = () => act(async () => new Promise((r) => setTimeout(r, 0)))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('indexedDB', fakeIndexedDb())
})
afterEach(async () => {
  await act(async () => root?.unmount())
  vi.unstubAllGlobals()
})

const file = {
  name: 'plan.txt',
  type: 'text/plain',
  offset: 4,
  data: new Blob(['plan']),
}

it('keeps the words and the files as they are, the newest first', async () => {
  await mount()
  await act(async () => stashPrompt('one', []))
  await act(async () => new Promise((r) => setTimeout(r, 2)))
  await act(async () => stashPrompt('see it', [file]))
  expect(list.state).toBe('ready')
  expect(list.rows.map(({ text }) => text)).toEqual(['see it', 'one'])
  expect(list.rows[0].files).toEqual([{ name: 'plan.txt', type: 'text/plain' }])
  let taken: StashedPrompt | null = null
  await act(async () => {
    taken = await takeStashed(list.rows[0].id)
  })
  expect(taken).toMatchObject({ text: 'see it', files: [file] })
  expect(list.rows.map(({ text }) => text)).toEqual(['one'])
  await act(async () => putBackStashed(taken as unknown as StashedPrompt))
  expect(list.rows.map(({ text }) => text)).toEqual(['see it', 'one'])
})

it('gives one entry to one of two tabs that ask at once', async () => {
  await mount()
  await act(async () => stashPrompt('one', []))
  const { id } = list.rows[0]
  const got = await Promise.all([takeStashed(id), takeStashed(id)])
  await settled()
  expect(got.filter(Boolean)).toHaveLength(1)
})

it('is back when the page that took it is gone, and only then', async () => {
  await mount()
  // Another page, that answers as long as it is there.
  const other = new BroadcastChannel('iii-prompt-stash')
  let there = true
  other.onmessage = ({ data }) => {
    if (there && data?.ask === 'page-b') other.postMessage({ here: 'page-b' })
  }
  const taken = { v: 1, id: 'x', at: 1, text: 'one', files: [] }
  await act(async () => putBackStashed(taken))
  const claim = (page: string) =>
    new Promise<void>((resolve) => {
      const request = indexedDB.open('iii-prompt-stash', 1)
      request.onsuccess = () => {
        const change = request.result.transaction('entries', 'readwrite')
        change.objectStore('entries').put({ ...taken, taken: page })
        change.oncomplete = () => resolve()
      }
    })
  await claim('page-b')
  other.postMessage('changed')
  await act(async () => new Promise((r) => setTimeout(r, 1_300)))
  expect(list.rows).toEqual([])
  expect(await takeStashed('x')).toBeNull()
  there = false
  other.postMessage('changed')
  await act(async () => new Promise((r) => setTimeout(r, 1_300)))
  expect(list.rows.map(({ text }) => text)).toEqual(['one'])
  // It was only slow. What it holds is not ours to settle.
  there = true
  other.postMessage({ here: 'page-b' })
  await act(async () => new Promise((r) => setTimeout(r, 50)))
  expect(list.rows).toEqual([])
  await act(async () => settleStashed('x'))
  there = false
  other.postMessage('changed')
  await act(async () => new Promise((r) => setTimeout(r, 1_300)))
  expect(list.rows).toHaveLength(1)
  other.close()
  await act(async () => void (await takeStashed('x')))
  await act(async () => settleStashed('x'))
  expect(list.rows).toEqual([])
})

it('refuses one too many and throws nothing away', async () => {
  await mount()
  await act(async () => {
    for (let n = 0; n < MAX_STASHED; n++) await stashPrompt(`${n}`, [])
  })
  await expect(stashPrompt('too many', [])).rejects.toBeInstanceOf(
    StashFullError,
  )
  await settled()
  expect(list.rows).toHaveLength(MAX_STASHED)
})

it('lists what a newer page wrote, and leaves it alone', async () => {
  await mount()
  const newer = { v: 9, id: 'n', at: 1, words: 'in another shape' }
  await act(async () => putBackStashed(newer as unknown as StashedPrompt))
  expect(list.rows).toEqual([
    { id: 'n', at: 1, text: '', files: [], readable: false },
  ])
  expect(await takeStashed('n')).toBeNull()
  await settled()
  expect(list.rows).toHaveLength(1)
})

it('says why this browser keeps nothing', async () => {
  vi.stubGlobal('indexedDB', undefined)
  await mount()
  await settled()
  expect(list).toMatchObject({ state: 'refused', rows: [] })
  await expect(stashPrompt('one', [])).rejects.toThrow('keeps nothing')
})
