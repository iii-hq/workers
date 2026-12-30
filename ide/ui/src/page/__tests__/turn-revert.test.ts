import { describe, expect, it } from 'vitest'
import { describeRevert, describeTurnRevert, type RevertFileResult } from '../turn-revert'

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

  it('names the new files that stay, and calls that no failure', () => {
    const stays = (path: string): RevertFileResult => ({ path, kind: 'created', action: 'left', success: false })
    const results = [done('/w/a.md'), stays('/w/new.md'), stays('/w/src/b.md')]
    const result = { session_id: 's', turn_id: 't', results, reverted: 1, failed: 0 }
    const left = ['/w/new.md', '/w/src/b.md']
    const short = (path: string) => path.replace('/w/', '')
    expect(describeRevert({ ...result, left }, short)).toBe(
      'reverted 1 file. New files that stay, as they can be the only copies: new.md, src/b.md',
    )
    const only = { ...result, results: results.slice(1), reverted: 0, left }
    expect(describeRevert(only, short)).toBe(
      'New files that stay, as they can be the only copies: new.md, src/b.md',
    )
    const many = Array.from({ length: 22 }, (_, n) => `/w/${n}`)
    expect(describeRevert({ ...result, left: many }, short)).toMatch(/: 0, 1, .*, 19, 2 more$/)
  })

  it('says when the turn changed more than its list names', () => {
    expect(note([done('/w/a.md')], 'the list was full')).toBe(
      'reverted 1 file. Other changes may still be there: the list was full',
    )
  })
})

describe('the question before undoing a turn', () => {
  it('gives no number, and says what stays', () => {
    const plain = describeTurnRevert()
    expect(plain).toBe(
      'The files this turn changed go back to how they were before it. ' +
        'New files go only if they still hold exactly what a file function wrote; the others stay and are named afterwards. ' +
        'Later edits to files that go back are lost.',
    )
    expect(describeTurnRevert(null)).toBe(plain)
    expect(describeTurnRevert('the turn changed more files than its list holds')).toMatch(
      /The turn may have changed more, and that stays as it is now: the turn changed more files than its list holds\. Later edits/,
    )
  })
})
