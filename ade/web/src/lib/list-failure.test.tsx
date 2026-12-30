// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { tellListFailure, tellStayed, useListFailure } from './list-failure'

let said: string | null
let root: Root
function Said() {
  said = useListFailure()
  return null
}
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
  act(() => root.render(<Said />))
})
afterEach(() => {
  act(() => {
    tellListFailure(null)
    root.unmount()
  })
  vi.unstubAllGlobals()
})
/** One undo of so many chats. */
const undo = (...titles: string[]) =>
  act(async () => {
    for (const title of titles) tellStayed(title, 'it needs you now')
  })

it('tells the chats that one undo left alone together', async () => {
  await undo('a')
  expect(said).toBe('“a” stays as it is: it needs you now.')
  await undo('b', 'c')
  expect(said).toBe(
    '2 chats stay as they are: “b” (it needs you now), “c” (it needs you now).',
  )
  await undo('a', 'b', 'c', 'd', 'e')
  expect(said).toContain('5 chats stay as they are')
  expect(said).toContain(' and 2 more.')
  expect(said).not.toContain('“d”')
})
