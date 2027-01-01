import { expect, it } from 'vitest'
import {
  shouldRecedeThreadListRow,
  type ThreadListStatus,
} from './threadStatus'

/** Read, unread. An open chat never steps back. */
const RECEDES: Record<ThreadListStatus, [boolean, boolean]> = {
  preparing: [true, true],
  working: [true, true],
  waiting: [true, true],
  ready: [true, false],
  input: [false, false],
  form: [false, false],
  action: [false, false],
  approval: [false, false],
  failed: [false, false],
  limited: [false, false],
}

it.each(Object.entries(RECEDES))('a row that is %s', (key, [read, unread]) => {
  const status = key as ThreadListStatus
  const recedes = (isUnread: boolean, isActive = false) =>
    shouldRecedeThreadListRow({ status, isUnread, isActive })
  expect([recedes(false), recedes(true)]).toEqual([read, unread])
  expect([recedes(false, true), recedes(true, true)]).toEqual([false, false])
})
