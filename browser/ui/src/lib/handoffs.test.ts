import { beforeEach, describe, expect, it } from 'vitest'
import type { BrowserHandoff, BrowserSessionInfo } from './browser'
import {
  handoffRead,
  handoffRequested,
  handoffResolved,
  resetHandoffs,
  waitingHandoffs,
} from './handoffs'

const ask = (id: string, timestamp: number): BrowserHandoff => ({
  handoff_id: id,
  instructions: `do ${id}`,
  confirm_label: 'Continue',
  timestamp,
})
const tab = (id: string, ...handoffs: BrowserHandoff[]) =>
  ({ session_id: id, handoffs }) as unknown as BrowserSessionInfo
const ids = () => waitingHandoffs().map((h) => `${h.session_id}:${h.handoff_id}`)

describe('what waits for a person', () => {
  beforeEach(() => resetHandoffs())

  it('has what was asked before anyone listened, from the list', () => {
    handoffRead()([tab('b1'), tab('b2', ask('h1', 1))])
    expect(ids()).toEqual(['b2:h1'])
  })

  it('has a request at once, however slow the list is', () => {
    const answer = handoffRead()
    handoffRequested({ session_id: 'b1', ...ask('h1', 1) })
    expect(ids()).toEqual(['b1:h1'])
    // That read began before the request, and does not know it.
    answer([tab('b1')])
    expect(ids()).toEqual(['b1:h1'])
    // One that began after it does.
    handoffRead()([tab('b1')])
    expect(ids()).toEqual([])
  })

  it('a slow read does not take away what a later one found', () => {
    const slow = handoffRead()
    handoffRead()([tab('b1', ask('h1', 1))])
    slow([tab('b1')])
    expect(ids()).toEqual(['b1:h1'])
  })

  it('a late read does not bring back a request that ended', () => {
    const answer = handoffRead()
    handoffRequested({ session_id: 'b1', ...ask('h1', 1) })
    handoffResolved({ session_id: 'b1', handoff_id: 'h1', via: 'timeout', timestamp: 5 })
    answer([tab('b1', ask('h1', 1))])
    expect(ids()).toEqual([])
  })

  it('a request that arrives after its own end does not show', () => {
    handoffResolved({ session_id: 'b1', handoff_id: 'h1', via: 'timeout', timestamp: 5 })
    handoffRequested({ session_id: 'b1', ...ask('h1', 1) })
    expect(ids()).toEqual([])
  })

  it('a restarted worker counts from h1 again, and its h1 shows', () => {
    handoffRequested({ session_id: 'b1', ...ask('h1', 1) })
    handoffResolved({ session_id: 'b1', handoff_id: 'h1', via: 'in_page', timestamp: 5 })
    handoffRead()([tab('b1', ask('h1', 9))])
    expect(ids()).toEqual(['b1:h1'])
  })
})
