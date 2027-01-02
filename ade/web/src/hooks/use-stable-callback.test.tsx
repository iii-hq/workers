// @vitest-environment jsdom
import { act, useEffect, useLayoutEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useStableCallback } from './use-stable-callback'

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
})
afterEach(() => vi.unstubAllGlobals())

const calls: string[] = []
const seen = new Set<() => string>()
function Child({ read }: { read: () => string }) {
  seen.add(read)
  useLayoutEffect(() => {
    calls.push(`layout ${read()}`)
    return () => {
      calls.push(`layout gone ${read()}`)
    }
  })
  useEffect(() => {
    calls.push(`effect ${read()}`)
    return () => {
      calls.push(`effect gone ${read()}`)
    }
  })
  return null
}
function Parent({ value }: { value: string }) {
  const read = useStableCallback(() => value)
  // A new `key` too, so that a child leaves in the same update.
  return <Child key={value} read={read} />
}

it('stays the same function and calls the one of the last draw', () => {
  act(() => root.render(<Parent value="first" />))
  act(() => root.render(<Parent value="second" />))
  expect(seen.size).toBe(1)
  expect([...seen][0]()).toBe('second')
  expect(calls).toEqual([
    'layout first',
    'effect first',
    'layout gone first',
    'layout second',
    // An effect's cleanup runs late: it already gets the new draw's.
    'effect gone second',
    'effect second',
  ])
  act(() => root.unmount())
})
