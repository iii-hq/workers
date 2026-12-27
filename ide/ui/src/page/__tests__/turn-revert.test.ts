import { describe, expect, it } from 'vitest'
import { lastRevertible, revertQuestion } from '../turn-revert'
import type { SessionTurnSummary } from '../turns'

const turn = (id: string, extra: Partial<SessionTurnSummary> = {}): SessionTurnSummary => ({
  turn_id: id,
  started_at: 1,
  ended_at: 2,
  file_count: 2,
  files: [],
  ...extra,
})

describe('revertQuestion', () => {
  it('names the turn, how many files, and what is lost', () => {
    const asked = revertQuestion(turn('t', { file_count: 1 }), 'Rename the page', 0)
    expect(asked.title).toBe('Revert "Rename the page"?')
    expect(asked.description).toContain('before the turn: 1 file.')
    expect(asked.description).toContain('Edits made after the turn to the same files are lost.')
  })

  it('names the one file when only that goes back', () => {
    const asked = revertQuestion(turn('t'), 'Rename the page', 0, ['/repo/src/page.ts'])
    expect(asked).toMatchObject({ title: 'Revert page.ts?', confirmLabel: 'Revert file' })
  })

  it('says in the same question that unsaved edits go too', () => {
    const plain = revertQuestion(turn('t'), 'Rename the page', 0)
    expect(plain.description).not.toContain('Unsaved')
    for (const paths of [undefined, ['/repo/src/page.ts']]) {
      const asked = revertQuestion(turn('t'), 'Rename the page', 2, paths)
      expect(asked.description).toContain('Unsaved changes in 2 open files are lost too.')
      expect(asked.tone).toBe('danger')
    }
  })

  it('still asks about a turn the list does not hold', () => {
    expect(revertQuestion(undefined, undefined, 0)).toMatchObject({ title: 'Revert this turn?' })
  })
})

describe('lastRevertible', () => {
  it('is the newest turn, unless it still runs or changed nothing', () => {
    const older = turn('old')
    expect(lastRevertible([turn('new'), older], null)?.turn_id).toBe('new')
    expect(lastRevertible([turn('new', { ended_at: null }), older], null)).toBeNull()
    expect(lastRevertible([turn('new'), older], 'new')).toBeNull()
    expect(lastRevertible([turn('new', { file_count: 0 }), older], null)).toBeNull()
    expect(lastRevertible([], null)).toBeNull()
  })
})
