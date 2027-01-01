import { describe, expect, test } from 'vitest'
import { inside, lockedWords, onlyLooks, type Stage, type Status } from '../src/api'

const status = (stage: Stage, locked: number | null = null) => ({ stage, locked }) as Status

describe('what a machine may show', () => {
  test('one that is in shows the chat', () => {
    expect(inside(status('ready'))).toBe(true)
    expect(onlyLooks(status('ready'))).toBe(false)
  })

  test('one that waits shows the open channels, once the server gave them', () => {
    expect(inside(status('new_machine'))).toBe(false)
    expect(inside(status('new_machine', 0))).toBe(true)
    expect(onlyLooks(status('new_machine', 0))).toBe(true)
  })

  test('nobody else shows anything', () => {
    for (const stage of ['refused', 'removed', 'no_team', 'blocked'] as const)
      expect(inside(status(stage, 3))).toBe(false)
    expect(inside(null)).toBe(false)
  })

  test('what waits is counted, not named', () => {
    expect(lockedWords(status('new_machine', 0))).toBe('')
    expect(lockedWords(status('new_machine', 1))).toBe('1 private conversation')
    expect(lockedWords(status('new_machine', 2))).toBe('2 private conversations')
  })
})
