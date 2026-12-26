import { describe, expect, it, vi } from 'vitest'
import { type GhRunner, NO_ANSWER, NOT_YET } from './chat-aside'
import { autoMergeLabel, autoMergeWaits, sureLabel } from './merge-button'
import { mergeQuestion, mergeWhenReady } from './merge-when-ready'

const pr = { repo: 'o/r', number: 7, url: 'https://github.com/o/r/pull/7' }
const open = {
  state: 'OPEN',
  isDraft: false,
  headRefOid: 'abcdef0123456789',
  baseRefName: 'main',
  mergeable: 'MERGEABLE',
  mergeStateStatus: 'BLOCKED',
}
const asked = {
  mergeable: 'MERGEABLE',
  status: 'BLOCKED',
  review: '',
  head: open.headRefOid,
  base: open.baseRefName,
}
const merging = {
  commit: asked.head,
  base: 'main',
  method: 'squash',
  provider: 'github',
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

const queue = 'If main has a merge queue, it goes in there instead.'

describe('mergeQuestion', () => {
  it('names the commit, the branch, the way and what a push does', () => {
    const { question, note, what } = mergeQuestion(pr, asked)
    expect(question).toBe(sureLabel('turn-on-auto-merge', merging))
    expect(note).toBe('Now at abcdef0.')
    expect(what).toBe(
      `${autoMergeLabel('squash')}: o/r#7, commit abcdef0 into main. ${autoMergeWaits('github')} ${queue}`,
    )
  })

  it.each(['CLEAN', 'HAS_HOOKS', 'UNSTABLE'])(
    'is about a merge now when it is %s',
    (status) => {
      const { question, note, what } = mergeQuestion(pr, { ...asked, status })
      expect(question).toBe(sureLabel('merge', merging))
      expect(note).toBe(`Merges at once. ${queue}`)
      expect(what).toBe(
        `Squash and merge: o/r#7, commit abcdef0 into main. ${queue}`,
      )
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
    const cutOff: GhRunner = async (args) =>
      args[1] === 'merge'
        ? { exitCode: null, stdout: '', stderr: '' }
        : github(open)(args)
    expect(await mergeWhenReady(cutOff, pr, asked)).toBe(NO_ANSWER)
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

  it.each([
    ['BLOCKED', 'CLEAN', 'Nothing is missing any more'],
    ['UNKNOWN', 'UNSTABLE', 'Nothing is missing any more'],
    ['BLOCKED', 'UNKNOWN', 'still working out'],
    ['CLEAN', 'UNKNOWN', 'still working out'],
    ['CLEAN', 'BLOCKED', 'A review is missing.'],
    ['CLEAN', 'BEHIND', 'Its branch is behind main'],
    ['CLEAN', 'DIRTY', 'It conflicts with main.'],
  ])(
    'hands over nothing that was asked about when %s and is %s by now',
    async (status, mergeStateStatus, words) => {
      const gh = github({
        ...open,
        mergeStateStatus,
        reviewDecision: 'REVIEW_REQUIRED',
      })
      const said = await mergeWhenReady(gh, pr, { ...asked, status })
      expect(said).toContain(words)
      expect(said).toContain('Nothing was merged.')
      expect(merges(gh)).toEqual([])
    },
  )

  it('hands over what still waits, or still needs nothing', async () => {
    for (const [status, mergeStateStatus, auto] of [
      ['UNKNOWN', 'BLOCKED', true],
      ['BLOCKED', 'BEHIND', true],
      ['CLEAN', 'UNSTABLE', false],
    ] as const) {
      const gh = github({ ...open, mergeStateStatus })
      const said = await mergeWhenReady(gh, pr, { ...asked, status })
      // Told to merge now and still open: it went into a queue.
      expect(said).toBe(auto ? null : NOT_YET)
      expect(merges(gh)[0][0].includes('--auto')).toBe(auto)
    }
  })

  it.each([
    ['merged', { ...open, mergeStateStatus: 'CLEAN', state: 'MERGED' }],
    ['not read again', null],
  ])('says nothing after a merge now that is %s', async (_, after) => {
    const gh = github({ ...open, mergeStateStatus: 'CLEAN' })
    const merge: GhRunner = async (args) =>
      merges(gh).length > 0
        ? { exitCode: 0, stdout: JSON.stringify(after), stderr: '' }
        : gh(args)
    expect(
      await mergeWhenReady(merge, pr, { ...asked, status: 'CLEAN' }),
    ).toBeNull()
  })
})
