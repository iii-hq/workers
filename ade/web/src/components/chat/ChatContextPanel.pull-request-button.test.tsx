// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatWatch } from '@/hooks/use-watches'
import { NO_ANSWER, NOT_YET } from '@/lib/chat-aside'
import {
  type ChatCapabilities,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { resetFoldedGroups } from '@/lib/context-groups'
import { sureLabel } from '@/lib/merge-button'
import type { Conversation } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/** A made-up GitHub: nothing here reaches the real one. */
const github = vi.hoisted(() => ({
  pr: {} as Record<string, unknown>,
  /** Another one, named in the chat. */
  below: null as Record<string, unknown> | null,
  /** Null: the read fails. */
  checks: [] as Record<string, unknown>[] | null,
  item: null as unknown,
  /** `github::item` is there and doesn't answer. */
  itemFails: false,
  steps: [] as unknown[],
  refuse: null as string | null,
  /** `gh` is cut off when it changes something, or the call to it is. */
  cutOff: false as boolean | 'call',
  /** Nothing can be read. */
  down: false,
  /** What a merge makes of it. */
  after: {} as Record<string, unknown>,
  /** The number this chat's watch is on; null when it can't be read. */
  watched: null as number | null,
  unwatch: null as string | null,
  dispose: null as string | null,
  /** Nor does it say how the watch stands. */
  status: null as string | null,
  calls: [] as string[],
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (fn: string, payload: { args?: string[] }) => {
      const args = payload.args ?? []
      if (fn === 'ade::context::list') return { items: [] }
      if (fn === 'shell::exec')
        return {
          exit_code: 0,
          stdout: args.includes('status')
            ? '## fix/till...origin/fix/till\n'
            : args.includes('remote')
              ? 'git@github.com:o/r.git\n'
              : '',
        }
      github.calls.push(fn === 'github::exec' ? args.join(' ') : fn)
      if (fn === 'github::item') {
        if (github.itemFails) throw new Error('Invocation timeout')
        return github.item
      }
      if (fn === 'github::pr::watch-status' || fn === 'github::pr::unwatch') {
        const ends = fn === 'github::pr::unwatch'
        const refused = ends ? github.unwatch : github.status
        if (refused) throw new Error(refused)
        return {
          watch_id: 'w1',
          repo: 'O/r',
          number: github.watched,
          status: ends ? 'stopped' : 'active',
          ...(ends ? { stopped_because: 'unwatched' } : {}),
          snapshot: {},
        }
      }
      if (fn === 'harness::observers::dispose') {
        if (github.dispose) throw new Error(github.dispose)
        return { removed: true }
      }
      if (fn === 'github::run::failed-log') return { steps: github.steps }
      if (fn !== 'github::exec' || github.down) throw new Error(fn)
      const said = (value: unknown) => ({
        value: { exit_code: 0, stdout: JSON.stringify(value), stderr: '' },
      })
      if (args[1] === 'list') return said([github.pr])
      if (args[1] === 'view')
        return said(args[2] === '8' ? github.below : github.pr)
      if (args[1] === 'checks') {
        if (!github.checks) throw new Error('no network')
        return github.checks.length > 0
          ? said(github.checks)
          : {
              value: {
                exit_code: 1,
                stdout: '',
                stderr: 'no checks reported on the branch',
              },
            }
      }
      if (args[1] === 'merge' && !github.refuse)
        github.pr = { ...github.pr, ...github.after }
      if (github.cutOff === 'call') throw new Error('Invocation timeout')
      return {
        value: {
          exit_code: github.cutOff ? null : github.refuse ? 1 : 0,
          stdout: '',
          stderr: github.refuse ?? '',
        },
      }
    },
  }),
}))
vi.mock('@/lib/panel-context', () => ({ requestPanelOpen: vi.fn() }))

import { ChatContextPanel } from './ChatContextPanel'
import { watchOf } from './PullRequestEye'

const ask = vi.fn()
const restore = vi.fn()
let root: Root | null = null
let view: HTMLElement

const settle = () =>
  act(async () => {
    for (let i = 0; i < 5; i += 1)
      await new Promise((resolve) => setTimeout(resolve, 0))
  })

async function render({
  metadata,
  capabilities = {},
}: {
  metadata?: Record<string, unknown>
  capabilities?: Partial<ChatCapabilities>
} = {}) {
  await act(async () => setChatCapabilitiesForTests(capabilities))
  if (!root) {
    view = document.body.appendChild(document.createElement('div'))
    root = createRoot(view)
  }
  const conversation: Conversation = {
    id: 'main',
    title: 'main',
    model: null,
    messages: github.below
      ? [
          {
            id: 'm1',
            role: 'assistant',
            content: 'It needs https://github.com/o/r/pull/8 first.',
            createdAt: 1,
          },
        ]
      : [],
    createdAt: 1,
    updatedAt: 1,
    workingDir: '/work/repo',
    sessionMetadata: metadata,
  }
  await act(async () =>
    root?.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={conversation}
          conversations={[conversation]}
          connectionState="connected"
          observers={
            github.watched === null
              ? []
              : [
                  {
                    id: 'o1',
                    functionId: 'github::pr::on-event',
                    args: { watch_id: 'w1' },
                    delivery: { kind: 'notify' },
                    action: 'Something happened',
                  },
                ]
          }
          observersListed
          onDisposeObserver={() => {}}
          onOpenConversation={() => {}}
          shellAvailable
          githubAvailable
          onAskAgent={ask}
          onDismissPullRequest={() => {}}
          onRestorePullRequest={restore}
          onAutoFixChange={() => {}}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}
/** The panel reads its pull requests again, as it does when the window does. */
const reread = async () => {
  await act(async () => void window.dispatchEvent(new Event('focus')))
  await settle()
}

const section = () =>
  view.querySelector<HTMLElement>(
    'section[aria-label="Pull requests and issues"]',
  )
const button = (name: string) =>
  [...document.querySelectorAll('button')].find(
    (el) => (el.getAttribute('aria-label') ?? el.textContent)?.trim() === name,
  )
const press = async (name: string) => {
  const target = button(name)
  expect(target, name).toBeDefined()
  await act(async () => target?.click())
  await settle()
}
const next = () =>
  [...(section()?.querySelectorAll('button') ?? [])]
    .map((el) => el.getAttribute('aria-label') ?? '')
    .filter((name) => /^(Resolve|Ready|Fix|Merge) #/.test(name))
const question = () =>
  document.querySelector<HTMLElement>('[role="alertdialog"]')
const confirm = () =>
  [...(question()?.querySelectorAll('button') ?? [])].find((el) =>
    /^(Merge|Retry merge)$/.test(el.textContent ?? ''),
  )
const mergeItem = () =>
  [...document.querySelectorAll<HTMLElement>('[role="menuitemcheckbox"]')].find(
    (el) => !el.textContent?.startsWith('Auto-fix'),
  )
const lists = () => github.calls.filter((call) => call.startsWith('pr list'))
const wrote = () =>
  github.calls.filter((call) => /^pr (merge|ready)/.test(call))

/** What `github::item` says of a plain repository. */
const SQUASHED = {
  pull: { base: 'main', methods: ['squash'], queue: false },
  can: { merge: true },
}
const PASSED = [{ name: 'test', bucket: 'pass' }]
const FAILED = [
  { name: 'test', bucket: 'pass' },
  {
    name: 'lint',
    bucket: 'fail',
    link: 'https://github.com/o/r/actions/runs/7/job/70',
  },
]

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
  ask.mockReset()
  restore.mockReset()
  Object.assign(github, {
    pr: {
      number: 9,
      title: 'Fix the till',
      url: 'https://github.com/o/r/pull/9',
      state: 'OPEN',
      isDraft: false,
      headRefName: 'fix/till',
      headRefOid: 'c0ffee1234567890',
      baseRefName: 'main',
      mergeable: 'MERGEABLE',
      mergeStateStatus: 'CLEAN',
      reviewDecision: 'APPROVED',
    },
    below: null,
    checks: PASSED,
    item: null,
    itemFails: false,
    steps: [],
    refuse: null,
    cutOff: false,
    down: false,
    after: { state: 'MERGED' },
    watched: null,
    unwatch: null,
    dispose: null,
    status: null,
    calls: [],
  })
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
})

describe("the button on a pull request's row", () => {
  it('is one, for what comes next, with no read of its own', async () => {
    await render()
    expect(next()).toEqual(['Merge #9'])
    expect(github.calls.map((call) => call.split(' ')[1])).toEqual([
      'list',
      'checks',
    ])
    github.checks = FAILED
    await reread()
    expect(next()).toEqual(['Fix #9'])
    github.checks = [{ bucket: 'pending' }]
    await reread()
    expect(next()).toEqual([])
    Object.assign(github.pr, { isDraft: true })
    await reread()
    expect(next()).toEqual(['Ready #9'])
    Object.assign(github.pr, { mergeable: 'CONFLICTING' })
    await reread()
    expect(next()).toEqual(['Resolve #9'])
    Object.assign(github.pr, { state: 'MERGED' })
    await reread()
    expect(next()).toEqual([])
  })

  it('says that the checks are unavailable, and offers nothing', async () => {
    github.checks = null
    await render()
    expect(section()?.textContent).toContain('Checks unavailable')
    expect(next()).toEqual([])
    github.checks = PASSED
    await reread()
    expect(section()?.textContent).toContain('1 passed')
    expect(next()).toEqual(['Merge #9'])
    // What was known stays in the line, but nothing is merged by it.
    github.checks = null
    await reread()
    expect(section()?.textContent).toContain('last known: 1 passed')
    expect(next()).toEqual([])
    await act(async () => button('Actions for o/r#9')?.click())
    const item = document.querySelector('[role="menuitemcheckbox"]')
    expect(item?.getAttribute('aria-disabled')).toBe('true')
    expect(item?.textContent).toContain('checks unavailable')
  })

  it('is grey with its reason when something is in the way', async () => {
    Object.assign(github.pr, {
      mergeStateStatus: 'BLOCKED',
      reviewDecision: 'REVIEW_REQUIRED',
    })
    await render()
    const merge = button('Merge #9')
    expect(merge?.getAttribute('aria-disabled')).toBe('true')
    const reason = merge?.getAttribute('aria-describedby') ?? ''
    expect(document.getElementById(reason)?.textContent).toBe(
      'A review is missing.',
    )
    await press('Merge #9')
    expect(question()).toBeNull()
    expect(wrote()).toEqual([])
  })

  it('marks a draft as ready at once', async () => {
    Object.assign(github.pr, { isDraft: true })
    await render()
    await press('Ready #9')
    expect(question()).toBeNull()
    expect(wrote()).toEqual(['pr ready 9 -R o/r'])
  })

  it('leaves the work to Auto-fix while that is on', async () => {
    github.checks = FAILED
    await render({
      metadata: {
        context_autofix: { 'o/r#9': { url: 'https://github.com/o/r/pull/9' } },
      },
    })
    expect(next()).toEqual([])
    expect(section()?.textContent).toContain('Auto-fix is on')
  })
})

describe('Fix and Resolve', () => {
  it('write into the composer, with the log, and send nothing', async () => {
    github.checks = FAILED
    github.steps = [{ job: 'lint', lines: ['unused import'], left_out: 0 }]
    await render({ capabilities: { failedLog: true } })
    await press('Fix #9')
    expect(ask).toHaveBeenCalledOnce()
    const [task, send] = ask.mock.calls[0] ?? []
    expect(send).toBe(false)
    expect(task).toContain('- `lint`')
    expect(task).not.toContain('- `test`')
    expect(task).toContain('```text\nunused import\n```')
    expect(document.body.textContent).toContain("It's in the composer.")
    expect(wrote()).toEqual([])
  })

  it('name the branches of a conflict', async () => {
    Object.assign(github.pr, { mergeable: 'CONFLICTING' })
    await render()
    await press('Resolve #9')
    expect(ask).toHaveBeenCalledExactlyOnceWith(
      expect.stringMatching(/conflicts[\s\S]*`fix\/till`[\s\S]*`main`/),
      false,
    )
  })
})

describe('Merge', () => {
  it('always asks, and merges the commit the question named', async () => {
    await render()
    await press('Merge #9')
    expect(wrote()).toEqual([])
    for (const part of [
      'Merge o/r#9?',
      'Fix the till',
      'c0ffee1',
      'from fix/till into main',
      'squashed',
      'Checks: 1 passed.',
    ])
      expect(question()?.textContent).toContain(part)
    await act(async () => confirm()?.click())
    await settle()
    expect(wrote()).toEqual([
      'pr merge 9 -R o/r --squash --match-head-commit c0ffee1234567890',
    ])
    expect(question()).toBeNull()
  })

  it('says when no checks ran', async () => {
    github.checks = []
    await render()
    await press('Merge #9')
    expect(question()?.textContent).toContain('No checks ran.')
  })

  it('merges the way the repository does, where the worker knows it', async () => {
    github.item = {
      pull: { base: 'main', methods: ['rebase', 'squash'], queue: false },
      can: { merge: true },
    }
    await render({ capabilities: { pullRequestItem: true } })
    await press('Merge #9')
    expect(question()?.textContent).toContain('rebased')
    await act(async () => confirm()?.click())
    await settle()
    expect(wrote()[0]).toContain('--rebase --match-head-commit')
  })

  it('asks nothing where this account may not merge', async () => {
    github.item = {
      pull: { base: 'main', methods: ['squash'], queue: false },
      can: { merge: false },
    }
    await render({ capabilities: { pullRequestItem: true } })
    await press('Merge #9')
    expect(question()).toBeNull()
    expect(section()?.textContent).toContain(
      'This account may not merge there.',
    )
  })

  it('goes into the merge queue where there is one, and says so', async () => {
    github.item = {
      pull: { base: 'main', methods: ['squash'], queue: true },
      can: { merge: true },
    }
    await render({ capabilities: { pullRequestItem: true } })
    await press('Merge #9')
    expect(question()?.textContent).toContain('through the merge queue')
    await act(async () => confirm()?.click())
    await settle()
    expect(wrote()).toEqual([
      'pr merge 9 -R o/r --auto --squash --match-head-commit c0ffee1234567890',
    ])
  })

  it('can ask again after a read that went wrong', async () => {
    // Not what the worker answers today.
    github.item = { pull: { base: 'main' } }
    await render({ capabilities: { pullRequestItem: true } })
    await press('Merge #9')
    expect(question()).toBeNull()
    expect(section()?.textContent).toContain("Couldn't read how o/r merges")
    github.item = SQUASHED
    await press('Merge #9')
    expect(question()?.textContent).toContain('Merge o/r#9?')
  })

  it.each([
    ['does not answer', { itemFails: true }, 'merges: Invocation timeout.'],
    ['has no pull request', { item: { pull: null } }, "didn't say how o/r"],
  ])('merges nothing when the worker %s', async (_, now, words) => {
    github.item = SQUASHED
    await render({ capabilities: { pullRequestItem: true } })
    // The question is open, and nobody can say any more how it is merged.
    await press('Merge #9')
    Object.assign(github, now)
    await act(async () => confirm()?.click())
    await settle()
    expect(question()?.textContent).toContain(words)
    expect(question()?.textContent).toContain('Nothing was merged. Try again.')
    await press('Close')
    // Nor is one asked about.
    await press('Merge #9')
    expect(question()).toBeNull()
    expect(section()?.textContent).toContain(words)
    expect(wrote()).toEqual([])
  })

  it('merges in no other way than the question said', async () => {
    github.item = SQUASHED
    await render({ capabilities: { pullRequestItem: true } })
    await press('Merge #9')
    github.item = {
      pull: { base: 'main', methods: ['rebase'], queue: false },
      can: { merge: true },
    }
    await act(async () => confirm()?.click())
    await settle()
    expect(question()?.textContent).toContain('another way now: its commits')
    expect(wrote()).toEqual([])
  })

  it('asks about a commit the panel has not read yet', async () => {
    await render()
    Object.assign(github.pr, { headRefOid: 'badcafe123' })
    await press('Merge #9')
    expect(question()?.textContent).toContain('commit badcafe')
    expect(question()?.textContent).not.toContain('A newer commit')
    expect(confirm()?.disabled).toBe(false)
    // Once it reads something else again, the question is out of date.
    Object.assign(github.pr, { headRefOid: 'feedbee456' })
    await reread()
    expect(question()?.textContent).toContain('A newer commit, feedbee')
    expect(confirm()?.disabled).toBe(true)
  })

  it('goes by the branch the question names, not by the one the row had', async () => {
    github.below = {
      ...github.pr,
      number: 8,
      url: 'https://github.com/o/r/pull/8',
      headRefName: 'step-1',
    }
    await render()
    Object.assign(github.pr, { baseRefName: 'step-1' })
    await press('Merge #9')
    expect(question()?.textContent).toContain('into step-1')
    expect(question()?.textContent).toContain('It builds on #8')
    expect(confirm()?.disabled).toBe(true)
  })

  it('does not merge a commit pushed since, and says so', async () => {
    await render()
    await press('Merge #9')
    // The panel hasn't read it again yet.
    Object.assign(github.pr, { headRefOid: 'badcafe123' })
    await act(async () => confirm()?.click())
    await settle()
    expect(wrote()).toEqual([])
    expect(question()?.textContent).toContain('A newer commit, badcafe')
  })

  it('does not merge into another branch than the one it named', async () => {
    await render()
    await press('Merge #9')
    Object.assign(github.pr, { baseRefName: 'release' })
    await act(async () => confirm()?.click())
    await settle()
    expect(wrote()).toEqual([])
    expect(question()?.textContent).toContain('It goes into release now')
    await reread()
    expect(confirm()?.disabled).toBe(true)
  })

  it('takes the answer away once it is no longer right', async () => {
    await render()
    await press('Merge #9')
    expect(confirm()?.disabled).toBe(false)
    github.checks = [{ bucket: 'pending' }]
    await reread()
    // The question itself never changes.
    expect(question()?.textContent).toContain('Checks: 1 passed.')
    expect(question()?.textContent).toContain('Its checks are running.')
    expect(confirm()?.disabled).toBe(true)
    github.checks = null
    await reread()
    expect(question()?.textContent).toContain("GitHub doesn't answer now")
    expect(confirm()?.disabled).toBe(true)
    github.checks = PASSED
    Object.assign(github.pr, { headRefOid: 'badcafe123' })
    await reread()
    expect(question()?.textContent).toContain('A newer commit, badcafe')
    expect(confirm()?.disabled).toBe(true)
  })

  it("shows GitHub's refusal in the question", async () => {
    github.refuse = 'GraphQL: Base branch was modified'
    await render()
    await press('Merge #9')
    await act(async () => confirm()?.click())
    await settle()
    expect(question()?.textContent).toContain('Base branch was modified')
  })
})

describe('a row that is old', () => {
  const states = {
    Merge: {},
    Ready: { isDraft: true },
    Fix: {},
    Resolve: { mergeable: 'CONFLICTING' },
  }
  it.each(Object.keys(states) as (keyof typeof states)[])(
    'has a grey "%s" that says why, until GitHub answers again',
    async (word) => {
      Object.assign(github.pr, states[word])
      if (word === 'Fix') github.checks = FAILED
      await render()
      expect(next()).toEqual([`${word} #9`])
      github.down = true
      await reread()
      const grey = button(`${word} #9`)
      expect(grey?.getAttribute('aria-disabled')).toBe('true')
      const reason = grey?.getAttribute('aria-describedby') ?? ''
      expect(document.getElementById(reason)?.textContent).toBe(
        'GitHub gave no answer.',
      )
      await press(`${word} #9`)
      expect(question()).toBeNull()
      expect(ask).not.toHaveBeenCalled()
      expect(wrote()).toEqual([])
      github.down = false
      await reread()
      expect(button(`${word} #9`)?.getAttribute('aria-disabled')).toBeNull()
    },
  )

  it('has nothing in its menu that goes by it either', async () => {
    for (const isDraft of [true, false]) {
      Object.assign(github.pr, { isDraft })
      github.down = false
      await (root ? reread() : render())
      github.down = true
      await reread()
      await press('Actions for o/r#9')
      const items = [
        ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
      ].filter((el) => /^(Ready for|Convert)/.test(el.textContent ?? ''))
      expect(items.length).toBeGreaterThan(0)
      for (const item of items) {
        expect(item.getAttribute('aria-disabled')).toBe('true')
        expect(item.textContent).toContain('GitHub gave no answer.')
        await act(async () => item.click())
      }
      await press('Actions for o/r#9')
    }
    expect(wrote()).toEqual([])
  })

  it('turns no auto-merge off', async () => {
    Object.assign(github.pr, { autoMergeRequest: { enabledAt: 'x' } })
    await render()
    github.down = true
    await reread()
    await press('Actions for o/r#9')
    expect(mergeItem()?.getAttribute('aria-disabled')).toBe('true')
    await act(async () => mergeItem()?.click())
    expect(wrote()).toEqual([])
  })

  it('takes the answer to a question away', async () => {
    await render()
    await press('Merge #9')
    expect(confirm()?.disabled).toBe(false)
    github.down = true
    await reread()
    expect(question()?.textContent).toContain("GitHub doesn't answer now")
    expect(confirm()?.disabled).toBe(true)
  })
})

describe('Merge, and what came of it', () => {
  it('says that it is not merged yet, until it is', async () => {
    github.after = {}
    await render()
    await press('Merge #9')
    await act(async () => confirm()?.click())
    await settle()
    expect(question()).toBeNull()
    expect(section()?.textContent).toContain('Not merged yet')
    expect(section()?.textContent).toContain(`#9: ${NOT_YET}`)
    Object.assign(github.pr, { state: 'MERGED' })
    await reread()
    expect(section()?.textContent).not.toContain('Not merged yet')
  })
})

describe('"Merge when ready" beside the button', () => {
  it('is said first in the line once it is on, whatever the button is', async () => {
    const row = () =>
      section()?.querySelector<HTMLElement>('button[aria-label^="#9"]')
    // Its place in the text: the line is cut at its end in a narrow panel.
    const line = () => row()?.textContent?.replace('#9Fix the till', '')
    const states: [checks: Record<string, unknown>[], line: string][] = [
      [[{ bucket: 'pending' }], '1 of 1 running· merge when ready#9 · open'],
      [FAILED, '1 failing· merge when ready#9 · open'],
      [[], 'merge when ready#9 · open'],
    ]
    Object.assign(github.pr, { autoMergeRequest: { enabledAt: 'x' } })
    for (const [checks, text] of states) {
      github.checks = checks
      await (root ? reread() : render())
      expect(line()).toBe(text)
      expect(row()?.getAttribute('aria-label')).toMatch(/, merge when ready$/)
      // It makes room for the words, and they say more.
      expect(section()?.querySelector('[data-pr-state]')).toBeNull()
    }
    Object.assign(github.pr, { autoMergeRequest: null })
    github.checks = [{ bucket: 'pending' }]
    await reread()
    expect(line()).toBe('1 of 1 running#9 · open')
    expect(row()?.getAttribute('aria-label')).not.toContain('merge when ready')
    expect(section()?.querySelector('[data-pr-state]')).not.toBeNull()
  })

  it('gives the same reason for one that builds on another', async () => {
    github.below = {
      ...github.pr,
      number: 8,
      title: 'Step one',
      url: 'https://github.com/o/r/pull/8',
      headRefName: 'step-1',
    }
    for (const mergeStateStatus of ['CLEAN', 'BLOCKED']) {
      Object.assign(github.pr, { baseRefName: 'step-1', mergeStateStatus })
      await (root ? reread() : render())
      const words = 'It builds on #8, which has to go in first.'
      const reason = button('Merge #9')?.getAttribute('aria-describedby') ?? ''
      expect(document.getElementById(reason)?.textContent).toBe(words)
      await press('Actions for o/r#9')
      expect(mergeItem()?.textContent).toContain(words)
      expect(mergeItem()?.getAttribute('aria-disabled')).toBe('true')
      await act(async () => mergeItem()?.click())
      await act(async () => mergeItem()?.click())
      await press('Actions for o/r#9')
    }
    expect(wrote()).toEqual([])
  })

  it('is held up by one that was only dismissed from the list', async () => {
    github.below = {
      ...github.pr,
      number: 8,
      title: 'Step one',
      url: 'https://github.com/o/r/pull/8',
      headRefName: 'step-1',
    }
    Object.assign(github.pr, { baseRefName: 'step-1' })
    await render({ metadata: { context_dismissed_prs: ['o/r#8'] } })
    expect(button('Actions for o/r#8')).toBeUndefined()
    const reason = button('Merge #9')?.getAttribute('aria-describedby') ?? ''
    expect(document.getElementById(reason)?.textContent).toBe(
      'It builds on #8, which has to go in first.',
    )
    await press('Actions for o/r#9')
    expect(mergeItem()?.getAttribute('aria-disabled')).toBe('true')
  })

  it("is not held up by a fork's branch of the same name", async () => {
    github.below = {
      ...github.pr,
      number: 8,
      title: 'From a fork',
      url: 'https://github.com/o/r/pull/8',
      headRefName: 'main',
      isCrossRepository: true,
    }
    await render()
    expect(section()?.textContent).toContain('From a fork')
    expect(button('Merge #9')?.getAttribute('aria-disabled')).toBeNull()
    await press('Merge #9')
    expect(question()).not.toBeNull()
  })

  it('is about how it stands after the button was refused', async () => {
    await render()
    // A check nobody requires has failed since the list was read.
    github.checks = FAILED
    Object.assign(github.pr, { mergeStateStatus: 'UNSTABLE' })
    await press('Merge #9')
    expect(section()?.textContent).toContain('A check failed.')
    expect(lists()).toHaveLength(2)
    expect(next()).toEqual(['Fix #9'])
    await press('Actions for o/r#9')
    expect(mergeItem()?.getAttribute('aria-disabled')).toBeNull()
  })

  it('is read again after a refusal in the question too', async () => {
    github.refuse = 'GraphQL: Base branch was modified'
    await render()
    await press('Merge #9')
    expect(lists()).toHaveLength(1)
    await act(async () => confirm()?.click())
    await settle()
    expect(lists()).toHaveLength(2)
    expect(question()?.textContent).toContain('Base branch was modified')
  })

  it.each([
    ['gh is cut off', true],
    ['its call is', 'call'],
  ])('does not offer the merge again when %s', async (_, cutOff) => {
    github.cutOff = cutOff as typeof github.cutOff
    // Read again, it still looks open.
    github.after = {}
    await render()
    await press('Merge #9')
    await act(async () => confirm()?.click())
    await settle()
    expect(wrote()).toHaveLength(1)
    expect(question()).toBeNull()
    expect(section()?.textContent).toContain('No answer from GitHub')
    expect(section()?.textContent).toContain(`#9: ${NO_ANSWER}`)
    expect(lists()).toHaveLength(2)
    // Asked again, it looks first.
    Object.assign(github.pr, { state: 'MERGED' })
    await press('Merge #9')
    expect(question()).toBeNull()
    expect(section()?.textContent).toContain('It is merged already.')
    expect(wrote()).toHaveLength(1)
  })

  it('speaks of the merge queue once the panel knows of it', async () => {
    github.item = {
      pull: { base: 'main', methods: ['squash'], queue: true },
      can: { merge: true },
    }
    await render({ capabilities: { pullRequestItem: true } })
    await press('Merge #9')
    await press('Cancel')
    Object.assign(github.pr, { mergeStateStatus: 'BLOCKED' })
    await reread()
    await press('Actions for o/r#9')
    await act(async () => mergeItem()?.click())
    expect(mergeItem()?.getAttribute('aria-label')).toBe(
      sureLabel('turn-on-auto-merge', {
        commit: 'c0ffee1',
        base: 'main',
        method: 'squash',
        provider: 'github',
        queues: true,
      }),
    )
    expect(mergeItem()?.textContent).not.toContain('squashed')
  })
})

describe('watching', () => {
  const EYE = 'Stop watching #9'

  it('has an eye on the one it watches; a click stops it, unasked', async () => {
    github.watched = 9
    await render()
    expect(next()).toEqual(['Merge #9'])
    // Seen at rest: a row's own actions show only under the pointer.
    expect(button(EYE)?.closest('.iii-ui-tree-item__action')).toBeNull()
    await press(EYE)
    expect(question()).toBeNull()
    // The watch first, then what listened to it.
    expect(github.calls.filter((call) => /unwatch|dispose/.test(call))).toEqual(
      ['github::pr::unwatch', 'harness::observers::dispose'],
    )
    expect(button(EYE)).toBeUndefined()
  })

  it('has none once nothing listens for this chat any more', () => {
    const pr = {
      repo: 'o/r',
      number: 9,
      url: 'https://github.com/o/r/pull/9',
    }
    const watch = {
      prefix: 'github::pr',
      state: { live: true, thing: 'O/r#9' },
      observers: [{ id: 'gone' }, { id: 'o1' }],
    } as unknown as ChatWatch
    expect(watchOf(pr, [watch], new Set(['o1']))).toBe(watch)
    expect(watchOf(pr, [watch], new Set())).toBeUndefined()
  })

  it('has none on another one', async () => {
    github.watched = 8
    await render()
    expect(button(EYE)).toBeUndefined()
  })

  it('keeps it, with the reason, when it could not stop', async () => {
    github.watched = 9
    github.unwatch = 'no network'
    await render()
    await press(EYE)
    expect(section()?.textContent).toContain('no network')
    expect(section()?.textContent).toContain('Still watching')
    expect(section()?.textContent).not.toContain('Pull request not changed')
    expect(button(EYE)).toBeDefined()
  })

  it('says that nobody knows when the worker never answers', async () => {
    github.watched = 9
    await render()
    github.unwatch = 'no network'
    github.status = 'no network'
    await press(EYE)
    expect(section()?.textContent).toContain('Not sure it stopped')
    expect(section()?.textContent).not.toContain('Still watching')
    expect(button(EYE)).toBeDefined()
  })

  it("doesn't say it still watches when only its observer stayed", async () => {
    github.watched = 9
    github.dispose = 'no network'
    await render()
    await press(EYE)
    expect(section()?.textContent).toContain('No longer watching')
    expect(button(EYE)).toBeUndefined()
  })

  it('is asked of the agent from the menu, and not sent', async () => {
    const watch = () =>
      [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
        (el) => el.textContent === 'Watch for changes',
      )
    await render({ capabilities: { pullRequestWatch: true } })
    await press('Actions for o/r#9')
    await act(async () => watch()?.click())
    await settle()
    expect(ask).toHaveBeenCalledExactlyOnceWith(
      'Watch https://github.com/o/r/pull/9 with `github::pr::watch` and tell me here what changes, until it is merged or closed.',
      false,
    )
  })

  it('is not offered twice, or where no worker can', async () => {
    const offered = async () => {
      await press('Actions for o/r#9')
      return document.body.textContent?.includes('Watch for changes')
    }
    await render()
    expect(await offered()).toBe(false)
    act(() => root?.unmount())
    root = null
    github.watched = 9
    await render({ capabilities: { pullRequestWatch: true } })
    expect(await offered()).toBe(false)
  })
})

describe('a merge queue that is gone', () => {
  it('is not spoken of again once GitHub said so', async () => {
    github.item = { ...SQUASHED, pull: { ...SQUASHED.pull, queue: true } }
    await render({ capabilities: { pullRequestItem: true } })
    await press('Merge #9')
    await press('Cancel')
    // One that isn't required has failed: the button is another one.
    github.checks = FAILED
    Object.assign(github.pr, { mergeStateStatus: 'UNSTABLE' })
    await reread()
    github.item = SQUASHED
    const twice = async () => {
      await press('Actions for o/r#9')
      await act(async () => mergeItem()?.click())
      const asked = mergeItem()?.textContent
      const later = Date.now() + 1_000
      const now = vi.spyOn(Date, 'now').mockReturnValue(later)
      await act(async () => mergeItem()?.click())
      now.mockRestore()
      await settle()
      return asked
    }
    expect(await twice()).toContain('when its turn comes')
    expect(wrote()).toEqual([])
    expect(section()?.textContent).toContain('main has no merge queue any more')
    expect(await twice()).toContain('Merges at once.')
    expect(wrote()).toEqual([
      'pr merge 9 -R o/r --squash --match-head-commit c0ffee1234567890',
    ])
  })
})

describe('dismissed pull requests', () => {
  it('can be brought back one by one', async () => {
    await render({
      metadata: { context_dismissed_prs: ['o/r#9', 'o/other#3'] },
    })
    expect(section()?.textContent).not.toContain('Fix the till')
    expect(view.textContent).not.toContain('Nothing gathered yet')
    await press('Show dismissed · 2')
    expect(section()?.textContent).toContain('Fix the till')
    // One button each, not two that do the same.
    expect(
      section()?.querySelectorAll('[aria-label*="o/other#3"]'),
    ).toHaveLength(1)
    await press('Show o/other#3 again')
    expect(restore).toHaveBeenCalledExactlyOnceWith('o/other#3')
  })

  it('have a row while they are linked, and no way back beside it', async () => {
    await render({
      metadata: {
        context_dismissed_prs: ['o/r#9', 'o/other#3'],
        linked_items: [
          {
            id: 'pull_request:github.com/o/r#9',
            kind: 'pull_request',
            provider: 'github',
            key: '9',
            url: 'https://github.com/o/r/pull/9',
          },
        ],
      },
    })
    expect(section()?.textContent).toContain('Fix the till')
    expect(section()?.textContent).toContain('#9 · open · linked')
    expect(next()).toEqual(['Merge #9'])
    await press('Show dismissed · 1')
    expect(button('Show o/other#3 again')).toBeDefined()
    expect(button('Show o/r#9 again')).toBeUndefined()
  })

  it('are not mentioned while there are none', async () => {
    await render()
    expect(section()?.textContent).not.toContain('dismissed')
  })
})
