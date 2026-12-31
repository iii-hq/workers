import type { ReactElement, ReactNode } from 'react'
import { beforeEach, expect, it, vi } from 'vitest'

// The bar as a plain function: these tests have no page to draw it on.
const react = vi.hoisted(() => ({ at: 0, slots: [] as unknown[] }))
vi.mock('react', async (original) => ({
  ...(await original<object>()),
  useEffect: () => {},
  useRef: () => ({ current: null }),
  useState: (first: unknown) => {
    const at = react.at++
    if (!(at in react.slots)) react.slots[at] = first
    return [react.slots[at], (next: unknown) => void (react.slots[at] = next)]
  },
}))
vi.mock('@iii-dev/console-ui', () => ({ IconButton: 'icon-button', SearchField: 'search-field' }))

import { TerminalFindBar } from '../TerminalFindBar'

type Props = Record<string, unknown> & { children?: ReactNode }

/** What is drawn now, by its label. */
function bar(session: Parameters<typeof TerminalFindBar>[0]['session']) {
  react.at = 0
  const drawn = TerminalFindBar({ session, focusId: 0, onClose: () => {} }) as ReactElement<Props>
  const parts = drawn.props.children as ReactElement<Props>[]
  return (label: string) => {
    const part = parts.find(({ props }) => props.label === label || props['aria-label'] === label)
    if (!part) throw new Error(`no ${label}`)
    return part.props
  }
}

beforeEach(() => {
  react.slots = []
})

// Prevents: "ready" is searched for while a build starts, and once it is printed
// the arrows stay off.
it('steps on without a match, which may have been printed since', () => {
  const find = vi.fn<() => { index: number; total: number } | null>(() => ({ index: -1, total: 0 }))
  const session = { find, endFind: vi.fn(), focus: vi.fn() }
  const arrows = () => ['Previous match', 'Next match'].map((label) => bar(session)(label).disabled)
  expect(arrows()).toEqual([true, true])
  ;(bar(session)('Find in the terminal').onChange as (text: string) => void)('ready')
  expect(arrows()).toEqual([false, false])

  find.mockReturnValue({ index: 0, total: 1 })
  ;(bar(session)('Next match').onClick as () => void)()
  expect(find).toHaveBeenLastCalledWith('ready', 'next')

  // A terminal that can't search says so, and a step would not help.
  find.mockReturnValue(null)
  ;(bar(session)('Find in the terminal').onChange as (text: string) => void)('ready?')
  expect(arrows()).toEqual([true, true])
})
