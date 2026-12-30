// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import {
  type GhRunner,
  keptRow,
  type PullRequestRow,
  withCounts,
} from '@/lib/chat-aside'
import { pullRequestButton } from '@/lib/pull-request-button'
import { useReadOnOpen } from './use-read-on-open'

;(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true

const merge = {
  mergeable: 'MERGEABLE',
  status: 'BLOCKED',
  review: '',
  base: 'main',
  head: 'aaaaaaa1',
}
const row: PullRequestRow = {
  repo: 'o/r',
  number: 9,
  url: 'https://github.com/o/r/pull/9',
  title: 'Branch PR',
  state: 'open',
  checks: 'pending',
  counts: { total: 1, passed: 0, failed: 0, running: 1 },
  additions: null,
  deletions: null,
  autoMerge: false,
  headRefName: 'feat/x',
  merge,
  mentioned: false,
}
const github = (state: string, headRefOid: string) => ({
  exitCode: 0,
  stdout: JSON.stringify({
    state,
    headRefOid,
    baseRefName: 'main',
    mergeable: 'MERGEABLE',
    mergeStateStatus: 'BLOCKED',
  }),
  stderr: '',
})
const refused = { exitCode: 1, stdout: '', stderr: 'HTTP 502' }

let root: Root
let hook: ReturnType<typeof useReadOnOpen>
let answers: ((out: Awaited<ReturnType<GhRunner>>) => void)[]

function Probe() {
  hook = useReadOnOpen(
    async () => () => new Promise((resolve) => answers.push(resolve)),
  )
  return null
}

beforeEach(async () => {
  answers = []
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})
afterEach(() => act(async () => root.unmount()))

const read = () => act(async () => void hook.read(row))
const answer = (index: number, out: Awaited<ReturnType<GhRunner>>) =>
  act(async () => answers[index](out))
const head = (shown: PullRequestRow) => shown.merge?.head

it('takes the answer of the read that began later, however long the other took', async () => {
  const slowList = hook.begin()
  await read()
  await answer(0, github('OPEN', 'bbbbbbb2'))
  expect(head(hook.withRead({ ...row, readAt: slowList }))).toBe('bbbbbbb2')
  const nextList = hook.begin()
  expect(head(hook.withRead({ ...row, readAt: nextList }))).toBe('aaaaaaa1')
})

it('is old while a newer read runs, and when it got no answer', async () => {
  const readAt = hook.begin()
  await read()
  const shown = () => hook.withRead({ ...row, readAt })
  expect(shown()).toMatchObject({ isOld: true, problem: undefined })
  await answer(0, refused)
  expect(shown()).toMatchObject({ isOld: true, problem: 'HTTP 502' })
  await read()
  expect(shown()).toMatchObject({ isOld: true, problem: undefined })
  await answer(1, github('OPEN', 'bbbbbbb2'))
  expect(shown().isOld).toBeUndefined()
  expect(head(shown())).toBe('bbbbbbb2')
  // The list tried after that, and failed.
  const failedAt = hook.begin()
  expect(hook.withRead({ ...row, readAt, failedAt })).toMatchObject({
    isOld: true,
    problem: 'GitHub gave no answer.',
    merge: { head: 'bbbbbbb2' },
  })
})

it('is as old as before when only its checks were read again', () => {
  const readAt = hook.begin()
  const failedAt = hook.begin()
  const [live] = withCounts([keptRow({ ...row, readAt }, failedAt)], {
    'o/r#9': { total: 1, passed: 1, failed: 0, running: 0 },
  })
  const shown = hook.withRead(live)
  expect(shown).toMatchObject({ checks: 'pass', isOld: true })
  expect(pullRequestButton(shown, { autoFix: false })).toEqual({
    kind: 'merge',
    blocked: 'GitHub gave no answer.',
  })
})

it('is not being read when GitHub left out how it stands', async () => {
  const shown = () =>
    hook.withRead({ ...row, merge: undefined, readAt: hook.begin() })
  expect(shown().problem).toBe('GitHub did not say how it stands.')
  const readAt = hook.begin()
  await read()
  expect(
    hook.withRead({ ...row, merge: undefined, readAt }).problem,
  ).toBeUndefined()
  // An answer without it takes the older facts away too.
  await answer(0, { exitCode: 0, stdout: '{"state":"OPEN"}', stderr: '' })
  expect(hook.withRead({ ...row, readAt })).toMatchObject({
    merge: undefined,
    problem: 'GitHub did not say how it stands.',
  })
})

it('counts only the newest of its own reads', async () => {
  await read()
  await read()
  await answer(1, github('OPEN', 'bbbbbbb2'))
  await answer(0, github('OPEN', 'ccccccc3'))
  expect(head(hook.withRead(row))).toBe('bbbbbbb2')
})

it('leaves nothing of the checks on one that is over', async () => {
  const readAt = hook.begin()
  const failedAt = hook.begin()
  await read()
  await answer(0, github('MERGED', 'aaaaaaa1'))
  expect(
    hook.withRead({ ...row, readAt, failedAt, checksRead: false }),
  ).toMatchObject({
    state: 'merged',
    checks: null,
    counts: null,
    checksRead: undefined,
  })
})

it('opens one again that was closed, if a later read says so', async () => {
  await read()
  await answer(0, github('OPEN', 'aaaaaaa1'))
  const closed = { ...row, state: 'closed' as const, readAt: 0 }
  // The news that it was closed came after that read.
  const failedAt = hook.begin()
  expect(hook.withRead({ ...closed, failedAt }).state).toBe('closed')
  await read()
  await answer(1, github('OPEN', 'aaaaaaa1'))
  expect(hook.withRead({ ...closed, failedAt }).state).toBe('open')
  // The engine alone lists this one, and goes on looking.
  expect(hook.withRead({ ...closed, readAt: undefined }).state).toBe('closed')
})
