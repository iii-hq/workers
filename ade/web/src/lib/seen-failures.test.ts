// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { nextSeenFailures, useSeenFailures } from './seen-failures'

type Row = Parameters<typeof nextSeenFailures>[2][number]
const failed = (id: string, updatedAt: number, since?: number): Row => ({
  id,
  status: 'error',
  updatedAt,
  ...(since === undefined
    ? {}
    : { statusSince: { status: 'error', since, reasonSince: since } }),
})
const none = new Set<string>()
const listed = (...rows: Row[]) => new Map(rows.map((row) => [row.id, row]))

describe('nextSeenFailures', () => {
  it('takes a failure as seen once its chat is on screen, not before', () => {
    const chats = [failed('a', 10), failed('b', 10)]
    expect(nextSeenFailures({}, listed(), chats, none)).toEqual({})
    expect(nextSeenFailures({}, listed(), chats, new Set(['a']))).toEqual({
      a: 10,
    })
  })

  it('stays seen when the chat is renamed', () => {
    const renamed = nextSeenFailures(
      { a: 10 },
      listed(failed('a', 10, 9)),
      [failed('a', 30, 9)],
      none,
    )
    expect(renamed).toEqual({ a: 30 })
    // The time as the engine has it, read back.
    expect(
      nextSeenFailures(
        renamed,
        listed(failed('a', 30, 9)),
        [failed('a', 31, 9)],
        none,
      ),
    ).toEqual({ a: 31 })
  })

  it('is new again after another turn, and after one nobody watched', () => {
    const seen = { a: 10 }
    // Another turn of this page's: the status began anew.
    expect(
      nextSeenFailures(
        seen,
        listed(failed('a', 10, 9)),
        [failed('a', 30, 29)],
        none,
      ),
    ).toBe(seen)
    // While the browser was closed: nothing to compare with, a later time.
    expect(nextSeenFailures(seen, listed(), [failed('a', 30)], none)).toBe(seen)
  })

  it('does not take along a failure that was never seen', () => {
    expect(
      nextSeenFailures({}, listed(failed('a', 10)), [failed('a', 30)], none),
    ).toEqual({})
  })

  it('forgets a chat that works again, and keeps one not listed yet', () => {
    const working: Row = { id: 'a', status: 'working', updatedAt: 40 }
    expect(
      nextSeenFailures({ a: 10, gone: 5 }, listed(), [working], none),
    ).toEqual({ gone: 5 })
  })

  it('never goes back to an earlier time, which another tab is ahead of', () => {
    const seen = { a: 1000 }
    const chats = [failed('a', 10)]
    expect(nextSeenFailures(seen, listed(...chats), chats, none)).toBe(seen)
    expect(nextSeenFailures(seen, listed(), chats, new Set(['a']))).toBe(seen)
  })
})

describe('useSeenFailures', () => {
  afterEach(() => {
    localStorage.clear()
    vi.unstubAllGlobals()
  })

  it('is seen once the chat was read on another device, not without a mark', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const root = createRoot(document.createElement('div'))
    const rows = ['unread', 'read', 'agent'].map((id) => ({
      ...failed(id, 90),
      statusChangedAt: 50,
    }))
    const marks: Record<string, number> = { unread: 49, read: 50 }
    const readAt = (id: string) => marks[id]
    let seen: ReadonlySet<string> = none
    const Probe = () => {
      seen = useSeenFailures(rows, none, true, readAt)
      return null
    }
    act(() => root.render(createElement(Probe)))
    expect([...seen]).toEqual(['read'])
    act(() => root.unmount())
  })

  it('takes a failure from while the connection was gone as new', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const root = createRoot(document.createElement('div'))
    let seen: ReadonlySet<string> = none
    const Probe = (props: {
      rows: Row[]
      visible: ReadonlySet<string>
      current: boolean
    }) => {
      seen = useSeenFailures(
        props.rows,
        props.visible,
        props.current,
        () => undefined,
      )
      return null
    }
    const show = (rows: Row[], current: boolean, visible = none) => {
      act(() => root.render(createElement(Probe, { rows, visible, current })))
      return [...seen]
    }
    const both = [failed('listed', 10, 9), failed('later', 10, 9)]
    expect(show(both, true, new Set(['listed', 'later']))).toHaveLength(2)
    expect(show(both, true)).toHaveLength(2)
    // The drop takes the start of every status along.
    const cut = [failed('listed', 10), failed('later', 10)]
    expect(show(cut, false)).toHaveLength(2)
    // Read again: one failed anew; the other is read a moment later.
    const read = [failed('listed', 500), cut[1]]
    expect(show(read, true)).toEqual(['later'])
    expect(show([read[0], failed('later', 500)], true)).toEqual([])
    // From here on a rename is only a rename again.
    expect(show(read, true, new Set(['listed']))).toContain('listed')
    expect(show([failed('listed', 600), cut[1]], true)).toContain('listed')
    // Opened without a connection, it was looked at too.
    const again = [failed('listed', 700)]
    expect(show(again, false)).toEqual([])
    expect(show(again, false, new Set(['listed']))).toEqual(['listed'])
    expect(show(again, true)).toEqual(['listed'])
    act(() => root.unmount())
  })
})
