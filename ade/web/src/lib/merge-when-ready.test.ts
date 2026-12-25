import { describe, expect, it, vi } from 'vitest'
import {
  mergeQuestion,
  mergeWhenReady,
  readMergeSubject,
} from './merge-when-ready'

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
}
const asked = { head: open.headRefOid, base: open.baseRefName }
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

describe('mergeQuestion', () => {
  const ask = async (gh: ReturnType<typeof answering>) => {
    const now = await readMergeSubject(gh, pr)
    if ('problem' in now) throw new Error(now.problem)
    return mergeQuestion(pr, now)
  }

  it('tells no checks from checks nobody could read', async () => {
    const failed = await ask(answering(open, 'HTTP 502: Bad Gateway'))
    expect(failed.description).toContain('Its checks could not be read.')
    const skipped = await ask(answering(open, [{ bucket: 'skipping' }]))
    expect(skipped.description).toContain('Checks: 1 skipped.')
    const { title, description } = await ask(answering(open))
    expect(title).toBe('Merge o/r#7 when it is ready?')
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

describe('mergeWhenReady', () => {
  it('passes on what gh says when the commit is no longer the newest', async () => {
    const moved = 'GraphQL: Head branch was modified. Review and try again.'
    const read = answering(open)
    const gh = async (args: string[]) =>
      args[1] === 'merge'
        ? { exitCode: 1, stdout: '', stderr: `${moved}\n` }
        : read(args)
    expect(await mergeWhenReady(gh, pr, asked)).toBe(moved)
  })

  it('hands over nothing that goes elsewhere by now', async () => {
    const read = answering({ ...open, baseRefName: 'release' })
    const gh = vi.fn(async (args: string[]) => read(args))
    expect(await mergeWhenReady(gh, pr, asked)).toContain(
      'It goes into release now, no longer into main.',
    )
    expect(gh.mock.calls.some(([args]) => args[1] === 'merge')).toBe(false)
  })
})
