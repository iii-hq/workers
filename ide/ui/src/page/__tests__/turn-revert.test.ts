import { describe, expect, it } from 'vitest'
import { lastWithChanges, revertQuestion } from '../turn-revert'

const turns = [
  { turn_id: 'new', title: null, started_at: 2, ended_at: 3, file_count: 1, files: [] },
  { turn_id: 'old', title: 'Tidy up', started_at: 0, ended_at: 1, file_count: 3, files: [] },
]

describe('the question before a turn is undone', () => {
  it('names the turn as the timeline does, and how many files go back', () => {
    expect(revertQuestion(turns, 'old')).toEqual({
      title: 'Revert "Tidy up"?',
      description:
        'Every file this turn changed goes back to how it was before the turn: 3 files. Edits made after the turn to the same files are lost.',
      confirmLabel: 'Revert turn',
    })
    // Without a title it is counted from the oldest.
    expect(revertQuestion(turns, 'new').title).toBe('Revert "Turn 2"?')
    expect(revertQuestion(turns, 'new').description).toContain('before the turn: 1 file. ')
  })

  it('still asks about a turn that is no longer on the list', () => {
    expect(revertQuestion(turns, 'gone')).toMatchObject({
      title: 'Revert this turn?',
      description: expect.stringMatching(/before the turn\. Edits made after/),
    })
  })

  it('says in the same question that unsaved changes go too', () => {
    expect(revertQuestion(turns, 'old', undefined, 2).description).toMatch(
      /the same files are lost\. So are the unsaved changes in 2 open files\.$/,
    )
    expect(revertQuestion(turns, 'new', undefined, 1).description).toMatch(/changes in 1 open file\.$/)
    expect(revertQuestion(turns, 'old', ['/w/a.ts'], 1).description).toMatch(
      /Later edits to it are lost, also the unsaved ones\.$/,
    )
  })

  it('is about the last turn that changed something', () => {
    const answered = { ...turns[0], turn_id: 'answered', file_count: 0 }
    expect(lastWithChanges([answered, ...turns])?.turn_id).toBe('new')
    expect(lastWithChanges([answered])).toBeUndefined()
  })

  it('names a single file, also of a turn that is not on the list', () => {
    expect(revertQuestion([], 'gone', ['/w/src/a.ts'])).toEqual({
      title: 'Revert a.ts?',
      description: 'The file goes back to how it was before this turn. Later edits to it are lost.',
      confirmLabel: 'Revert file',
    })
  })
})
