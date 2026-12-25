import { describe, expect, it, vi } from 'vitest'
import { autoMergeLabel, autoMergeWaits, sureLabel } from './merge-button'
import { mergeQuestion, mergeWhenReady } from './merge-when-ready'

const pr = { repo: 'o/r', number: 7, url: 'https://github.com/o/r/pull/7' }
const open = {
  state: 'OPEN',
  isDraft: false,
  headRefOid: 'abcdef0123456789',
  baseRefName: 'main',
}
const asked = {
  mergeable: 'MERGEABLE',
  status: 'BLOCKED',
  review: '',
  head: open.headRefOid,
  base: open.baseRefName,
}
/** GitHub, with the pull request as it is now and its answer to a merge. */
const github = (now: object | null, stderr = '') =>
  vi.fn(async (args: string[]) =>
    args[1] === 'merge'
      ? { exitCode: stderr ? 1 : 0, stdout: '', stderr }
      : { exitCode: 0, stdout: JSON.stringify(now), stderr: '' },
  )
const merges = (gh: ReturnType<typeof github>) =>
  gh.mock.calls.filter(([args]) => args[1] === 'merge')

describe('mergeQuestion', () => {
  it('names the commit, the branch, the way and what a push does', () => {
    const { question, note, what } = mergeQuestion(pr, asked)
    expect(question).toBe(
      sureLabel('turn-on-auto-merge', asked.head, 'main', 'github'),
    )
    expect(note).toBe('Now at abcdef0, squashed.')
    expect(what).toBe(
      `${autoMergeLabel('squash')}: o/r#7, commit abcdef0 into main. ${autoMergeWaits('github')}`,
    )
  })

  it.each(['CLEAN', 'HAS_HOOKS', 'UNSTABLE'])(
    'is about a merge now when it is %s',
    (status) => {
      const { question, note, what } = mergeQuestion(pr, { ...asked, status })
      expect(question).toBe(sureLabel('merge', asked.head, 'main', 'github'))
      expect(note).toContain('merged now')
      expect(what).toBe('Squash and merge: o/r#7, commit abcdef0 into main.')
    },
  )
})

describe('mergeWhenReady', () => {
  it('passes on what gh says, or what to look at', async () => {
    const moved = 'GraphQL: Head branch was modified. Review and try again.'
    expect(await mergeWhenReady(github(open, `${moved}\n`), pr, asked)).toBe(
      moved,
    )
    expect(
      await mergeWhenReady(github(open, 'gh failed.'), pr, asked),
    ).toContain('Check that this repository allows auto-merge')
    expect(await mergeWhenReady(github(open), pr, asked)).toBeNull()
  })

  it.each([
    [{ ...open, baseRefName: 'release' }, 'It goes into release now'],
    [{ ...open, headRefOid: '1111111222' }, 'A newer commit, 1111111'],
    [{ ...open, state: 'MERGED' }, 'It is merged already.'],
    [{ ...open, isDraft: true }, 'It is a draft.'],
    [{ ...open, headRefOid: '' }, 'Nothing was merged.'],
    [null, 'Nothing was merged.'],
  ])('hands over nothing that is %o by now', async (now, words) => {
    const gh = github(now)
    expect(await mergeWhenReady(gh, pr, asked)).toContain(words)
    expect(merges(gh)).toEqual([])
  })
})
