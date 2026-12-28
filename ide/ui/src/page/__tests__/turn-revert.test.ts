import { describe, expect, it } from 'vitest'
import { describeRevert, type RevertFileResult } from '../turn-revert'

const done = (path: string): RevertFileResult => ({ path, kind: 'modified', action: 'restored', success: true })
const left = (path: string): RevertFileResult => ({
  path,
  kind: 'modified',
  action: 'unavailable',
  success: false,
  error: 'nothing was kept',
})

const note = (results: RevertFileResult[], unlisted?: string) =>
  describeRevert({
    session_id: 's',
    turn_id: 't',
    results,
    reverted: results.filter((r) => r.success).length,
    failed: results.filter((r) => !r.success).length,
    unlisted,
  })

describe('the note after undoing a turn', () => {
  it('names what stayed as it was, and why', () => {
    expect(note([done('/w/a.md'), left('/w/inner/b.md')])).toBe(
      'reverted 1, 1 could not be reverted (b.md): nothing was kept',
    )
  })

  it('names three and counts the rest', () => {
    const many = ['a', 'b', 'c', 'd', 'e'].map((name) => left(`/w/${name}.md`))
    expect(note(many)).toBe(
      'reverted 0, 5 could not be reverted (a.md, b.md, c.md, 2 more): nothing was kept',
    )
  })

  it('says it short when everything went back', () => {
    expect(note([done('/w/a.md')])).toBe('reverted 1 file')
  })

  it('says when the turn changed more than its list names', () => {
    expect(note([done('/w/a.md')], 'the list was full')).toBe(
      'reverted 1 file. Other changes may still be there: the list was full',
    )
  })
})
