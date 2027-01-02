// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ChecksMark, checksWords } from '@/components/chat/ChecksMark'
import type { GhRunner, PullRequestRef } from '@/lib/chat-aside'
import {
  KNOWN_FOR_MS,
  noteChecks,
  resetKnownChecksForTests,
} from '@/lib/known-checks'
import type { LinkedItem } from '@/lib/linked-items'
import { FOLLOWED_AT_MOST, useChecks, useFollowChecks } from './use-checks'
import { LIVE_CHECKS_MS, SLOW_ROUND } from './use-live-checks'

const pr = (number: number): PullRequestRef => ({
  repo: 'o/r',
  number,
  url: `https://github.com/o/r/pull/${number}`,
})
const item = (url: string): LinkedItem => {
  const [, repo, key] = /com\/(.*)\/pull\/(.*)$/.exec(url) ?? []
  return {
    id: `pull_request:github.com/${repo}#${key}`,
    kind: 'pull_request',
    provider: 'github',
    host: 'github.com',
    scope: repo,
    key,
    label: `#${key}`,
    url,
  }
}
let running = 2
const gh = vi.fn<GhRunner>(async () => ({
  exitCode: 8,
  stdout: JSON.stringify(
    Array.from({ length: 3 }, (_, i) => ({
      bucket: i < running ? 'pending' : 'pass',
    })),
  ),
  stderr: '',
}))

function Badge({ addresses }: { addresses: string[] }) {
  const checks = useChecks(addresses.map(item))
  return checks ? (
    <b title={checksWords(checks)}>
      <ChecksMark counts={checks.counts} runningNow={checks.runningNow} />
    </b>
  ) : null
}
function Chat({ open, hidden }: { open: PullRequestRef[]; hidden?: boolean }) {
  const ref = useRef<HTMLDivElement>(null)
  useFollowChecks({
    open,
    gh: async () => gh,
    since: '',
    shown: () => ref.current,
  })
  return <div ref={ref} style={{ visibility: hidden ? 'hidden' : 'visible' }} />
}

let root: Root
let box: HTMLElement
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  running = 2
  gh.mockClear()
  box = document.createElement('div')
  document.body.append(box)
  root = createRoot(box)
})
afterEach(async () => {
  await act(() => root.unmount())
  box.remove()
  resetKnownChecksForTests()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const pass = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

describe('checks, the same everywhere', () => {
  it('shows elsewhere what the open chat reads, as it changes', async () => {
    const ui = (
      <>
        <Chat open={[pr(1)]} />
        <Badge addresses={[pr(1).url]} />
        <Badge addresses={[pr(1).url, pr(2).url]} />
      </>
    )
    await act(async () => root.render(ui))
    await pass(0)
    const badges = [...box.querySelectorAll('b')]
    expect(badges.map((badge) => badge.textContent)).toEqual(['2/3', '2/3'])
    expect(badges.map((badge) => badge.title)).toEqual([
      'checks: 2 of 3 running',
      'checks: 2 of 3 running, in 1 of 2 open pull requests',
    ])
    running = 1
    await pass(LIVE_CHECKS_MS)
    expect(badges[0].textContent).toBe('1/3')
    expect(gh).toHaveBeenCalledTimes(2)
  })

  it('says that it is only the last known once the chat is gone for a while', async () => {
    const badge = <Badge key="badge" addresses={[pr(1).url]} />
    await act(async () =>
      root.render([<Chat key="chat" open={[pr(1)]} />, badge]),
    )
    await pass(0)
    expect(box.querySelector('b')).not.toBeNull()
    await act(async () => root.render([badge]))
    await pass(KNOWN_FOR_MS)
    expect(box.querySelector('b')?.title).toBe(
      'checks, last known: 2 of 3 running',
    )
    expect(box.querySelector('.rounded-full')?.className).not.toContain('pulse')
  })

  it('is drawn to a string as well', () => {
    const badge = <Badge addresses={[pr(1).url]} />
    expect(renderToStaticMarkup(badge)).toBe('')
    noteChecks(pr(1), { total: 3, passed: 1, failed: 0, running: 2 })
    expect(renderToStaticMarkup(badge)).toContain('2/3')
  })

  it('goes on reading what runs when the list changes in between', async () => {
    const badge = <Badge key="badge" addresses={[pr(1).url]} />
    const show = (open: PullRequestRef[]) =>
      act(async () => root.render([<Chat key="chat" open={open} />, badge]))
    await show([pr(1)])
    // Past the first rounds, in which everything is read.
    await pass(LIVE_CHECKS_MS * (SLOW_ROUND + 1))
    await show([pr(1), pr(2)])
    running = 1
    await pass(LIVE_CHECKS_MS)
    expect(box.querySelector('b')?.textContent).toBe('1/3')
  })

  it('reads again soon when the chat comes back on screen', async () => {
    running = 0
    const show = (hidden: boolean) =>
      act(async () =>
        root.render([
          <Chat key="chat" open={[pr(1)]} hidden={hidden} />,
          <Badge key="badge" addresses={[pr(1).url]} />,
        ]),
      )
    await show(false)
    await pass(LIVE_CHECKS_MS * SLOW_ROUND)
    await show(true)
    await pass(KNOWN_FOR_MS)
    expect(box.querySelector('b')?.title).toContain('last known')
    await show(false)
    await pass(LIVE_CHECKS_MS)
    expect(box.querySelector('b')?.title).toBe('checks: 3 passed')
  })

  it('reads the newest few of many, and none out of sight', async () => {
    const many = Array.from({ length: 8 }, (_, i) => pr(i + 1))
    await act(async () => root.render(<Chat open={many} hidden />))
    await pass(0)
    expect(gh).not.toHaveBeenCalled()
    await act(async () => root.render(<Chat key="shown" open={many} />))
    await pass(0)
    expect(gh).toHaveBeenCalledTimes(FOLLOWED_AT_MOST)
    expect(gh.mock.calls.flat(2)).toContain('8')
  })
})
