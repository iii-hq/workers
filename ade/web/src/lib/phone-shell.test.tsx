// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { usePhoneBack } from './phone-shell'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let root: Root
beforeEach(() => {
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  await popped()
})

const popped = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 30))
  })

function Screen({ open, onBack }: { open: boolean; onBack: () => void }) {
  usePhoneBack(open, onBack)
  return null
}

/** A conversation, its Context page over it, a side chat over that. */
async function draw(open: [boolean, boolean, boolean], backs: (() => void)[]) {
  await act(async () =>
    root.render(
      open.map((on, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: three fixed screens
        <Screen key={i} open={on} onBack={backs[i]} />
      )),
    ),
  )
}

describe('the phone’s back over screens that lie on one another', () => {
  it('leaves the one on top, and only that one', async () => {
    const backs = [vi.fn(), vi.fn(), vi.fn()]
    await draw([true, false, false], backs)
    await draw([true, true, false], backs)
    await draw([true, true, true], backs)
    window.history.back()
    await popped()
    expect(backs.map((back) => back.mock.calls.length)).toEqual([0, 0, 1])
  })

  it('stays quiet when a screen leaves by its own button', async () => {
    const backs = [vi.fn(), vi.fn(), vi.fn()]
    await draw([true, false, false], backs)
    await draw([true, true, false], backs)
    await draw([true, true, true], backs)
    await draw([true, true, false], backs)
    await popped()
    expect(backs.every((back) => back.mock.calls.length === 0)).toBe(true)
    // The next back is the Context page's.
    window.history.back()
    await popped()
    expect(backs.map((back) => back.mock.calls.length)).toEqual([0, 1, 0])
  })

  it('takes two that close together in one step', async () => {
    const backs = [vi.fn(), vi.fn(), vi.fn()]
    await draw([true, false, false], backs)
    await draw([true, true, false], backs)
    await draw([true, true, true], backs)
    await draw([true, false, false], backs)
    await popped()
    expect(backs.every((back) => back.mock.calls.length === 0)).toBe(true)
    window.history.back()
    await popped()
    expect(backs.map((back) => back.mock.calls.length)).toEqual([1, 0, 0])
  })
})
