import { afterEach, describe, expect, it, vi } from 'vitest'
import { type GhRunner, NO_ANSWER, NOT_YET } from './chat-aside'
import { setChatCapabilitiesForTests } from './chat-capabilities'
import { autoMergeLabel, autoMergeWaits, sureLabel } from './merge-button'
import {
  mergeNow,
  mergeNowQuestion,
  mergeQuestion,
  mergeWhenReady,
  readMergeSubject,
} from './merge-when-ready'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => answer() }),
}))
/** What `github::item` says of a branch with a merge queue. */
const item = {
  pull: { methods: ['squash'], queue: true },
  can: { merge: true },
}
let answer: () => unknown = () => item
const withQueue = () => setChatCapabilitiesForTests({ pullRequestItem: true })
afterEach(() => {
  answer = () => item
  setChatCapabilitiesForTests(null)
})

const pr = { repo: 'o/r', number: 7, url: 'https://github.com/o/r/pull/7' }
const open = {
  number: 7,
  title: 'Fix the till',
  url: pr.url,
  state: 'OPEN',
  isDraft: false,
  headRefName: 'fix/till',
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
const NONE = "no checks reported on the 'fix/till' branch"
const answering =
  (now: object | null, checks?: { bucket: string }[] | string) =>
  async (args: string[]) => {
    if (args[1] !== 'checks') {
      return { exitCode: 0, stderr: '', stdout: JSON.stringify(now) }
    }
    // Without rows gh writes only to stderr.
    return Array.isArray(checks)
      ? { exitCode: 8, stderr: '', stdout: JSON.stringify(checks) }
      : { exitCode: 1, stderr: checks ?? NONE, stdout: '' }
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
      : {
          exitCode: 0,
          stdout: JSON.stringify(args[1] === 'checks' ? [] : now),
          stderr: '',
        },
  )
const merges = (gh: ReturnType<typeof github>) =>
  gh.mock.calls.filter(([args]) => args[1] === 'merge')

describe('readMergeSubject', () => {
  it('counts a cancelled check as failed', async () => {
    const buckets = ['pass', 'pass', 'fail', 'cancel', 'pending', 'skipping']
    const now = await readMergeSubject(
      answering(
        open,
        buckets.map((bucket) => ({ bucket })),
      ),
      pr,
    )
    expect(now).toMatchObject({
      head: 'abcdef0123456789',
      checks: { passed: 2, failed: 2, running: 1, skipped: 1 },
    })
  })

  it('says why there is nothing to ask', async () => {
    const problem = async (now: object | null) =>
      (await readMergeSubject(answering(now), pr)) as { problem?: string }
    expect((await problem({ ...open, state: 'MERGED' })).problem).toBe(
      'It is merged already.',
    )
    expect((await problem({ ...open, isDraft: true })).problem).toBe(
      'It is a draft.',
    )
    expect((await problem({ ...open, headRefOid: '' })).problem).toContain(
      'Nothing was merged.',
    )
    expect(await readMergeSubject(async () => null, pr)).toHaveProperty(
      'problem',
    )
  })
})

describe('mergeNowQuestion', () => {
  const ask = async (gh: ReturnType<typeof answering>) => {
    const now = await readMergeSubject(gh, pr)
    if ('problem' in now) throw new Error(now.problem)
    return mergeNowQuestion(pr, now, 'squash')
  }

  it('tells no checks from checks nobody could read', async () => {
    const failed = await ask(answering(open, 'HTTP 502: Bad Gateway'))
    expect(failed.description).toContain('Its checks could not be read.')
    const skipped = await ask(answering(open, [{ bucket: 'skipping' }]))
    expect(skipped.description).toContain('Checks: 1 skipped.')
    const { title, description } = await ask(answering(open))
    expect(title).toBe('Merge o/r#7?')
    expect(description).toContain(
      'commit abcdef0, goes from fix/till into main',
    )
    expect(description).toContain('No checks ran.')
  })

  it('names the fork a branch comes from', async () => {
    const { description } = await ask(
      answering({
        ...open,
        headRefName: 'main',
        isCrossRepository: true,
        headRepositoryOwner: { login: 'ada' },
      }),
    )
    expect(description).toContain('goes from ada:main into main')
  })
})

describe('mergeNow', () => {
  it('puts it into the merge queue where there is one', async () => {
    withQueue()
    const read = answering({
      ...open,
      mergeable: 'MERGEABLE',
      mergeStateStatus: 'CLEAN',
    })
    const gh = vi.fn(async (args: string[]) => read(args))
    await mergeNow(gh, pr, asked, 'queue')
    expect(gh.mock.calls.at(-1)?.[0].join(' ')).toBe(
      'pr merge 7 -R o/r --auto --squash --match-head-commit abcdef0123456789',
    )
  })

  it('says so when it is still open after that', async () => {
    const now = { ...open, mergeable: 'MERGEABLE', mergeStateStatus: 'CLEAN' }
    const becoming = (state: string) => {
      let merged = false
      return async (args: string[]) => {
        if (args[1] === 'merge') merged = true
        return answering(merged ? { ...now, state } : now)(args)
      }
    }
    expect(await mergeNow(becoming('OPEN'), pr, asked, 'squash')).toBe(NOT_YET)
    expect(await mergeNow(becoming('MERGED'), pr, asked, 'squash')).toBeNull()
    // The question said that it goes into the queue.
    withQueue()
    expect(await mergeNow(becoming('OPEN'), pr, asked, 'queue')).toBeNull()
  })
})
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

  it('speaks of the merge queue, and of no way to merge, where there is one', () => {
    const later = mergeQuestion(pr, asked, true)
    const queues = { ...merging, queues: true }
    expect(later.question).toBe(sureLabel('turn-on-auto-merge', queues))
    expect(later.note).toBe('Now at abcdef0.')
    expect(later.what).toContain(autoMergeWaits('github', true))
    const now = mergeQuestion(pr, { ...asked, status: 'CLEAN' }, true)
    expect(now.question).toBe(sureLabel('merge', queues))
    for (const words of [...Object.values(later), ...Object.values(now)])
      expect(words).not.toMatch(/squash/i)
  })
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
    [
      () => {
        throw new Error('Invocation timeout')
      },
      "Couldn't read how o/r merges: Invocation timeout. Nothing was merged. Try again.",
    ],
    [
      () => ({ pull: null }),
      "GitHub didn't say how o/r merges. Nothing was merged. Try again.",
    ],
    [
      // The worker's last answer, up to six hours old.
      () => ({ ...item, late: { code: 'offline', message: 'No network.' } }),
      "Couldn't read how o/r merges: No network. Nothing was merged. Try again.",
    ],
    [
      () => ({ ...item, can: { merge: false } }),
      'This account may not merge there.',
    ],
  ])(
    'hands over nothing while nobody can say how it merges',
    async (says, problem) => {
      withQueue()
      answer = says
      const gh = github(open)
      expect(await mergeWhenReady(gh, pr, asked)).toBe(problem)
      expect(merges(gh)).toEqual([])
    },
  )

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

  it('merges nothing at once that was to wait its turn in a queue', async () => {
    withQueue()
    const gh = github({ ...open, mergeStateStatus: 'CLEAN' })
    const now = { ...asked, status: 'CLEAN' }
    const gone = vi.fn()
    expect(await mergeWhenReady(gh, pr, now, true, gone)).toBeNull()
    expect(gone).not.toHaveBeenCalled()
    expect(merges(gh)).toHaveLength(1)
    answer = () => ({
      ...item,
      late: null,
      pull: { ...item.pull, queue: false },
    })
    expect(await mergeWhenReady(gh, pr, now, true, gone)).toBe(
      'main has no merge queue any more, so it would not wait its turn. Nothing was merged. Look at it first.',
    )
    expect(gone).toHaveBeenCalledOnce()
    expect(merges(gh)).toHaveLength(1)
    // Where nobody knew of the queue, the question said "if it has one".
    answer = () => item
    await mergeWhenReady(gh, pr, now)
    expect(merges(gh)).toHaveLength(2)
  })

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

  it('merges nothing at once while nobody says how its checks stand', async () => {
    const answers = github({ ...open, mergeStateStatus: 'CLEAN' })
    const gh: GhRunner = async (args) =>
      args[1] === 'checks'
        ? { exitCode: 1, stdout: '', stderr: 'timeout' }
        : answers(args)
    expect(await mergeWhenReady(gh, pr, { ...asked, status: 'CLEAN' })).toBe(
      'Its checks could not be read. Nothing was merged. Try again.',
    )
    expect(merges(answers)).toEqual([])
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
