// The mini chat: one small window on every project place. No agent: a pill and a composer that starts one; at
// work: its steps, its last lines and the composer; asking: the question with its choices; done: what it made and
// the next action. It is never hidden: while the full chat is open beside the page it is its pill.

import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { CloudPage } from '../CloudPage'
import { agent, agentStatus, base, DEPLOY_BASE, pr, ready, T } from '../fixtures/base'
import type { AgentFeed, Status } from '../types'
import { ui } from './hooks-mock'
import { fakeHost } from './host'
import { btn, click, cloudAnswers, ctx, el, flush, mount, root, usePage, where } from './util'

usePage()

// A place that is not the Check: the environment's page.
const place = ctx({ at: 'env', env: base.project!.environment!.id })
const withAgent = (state: Parameters<typeof agent>[0], over: Partial<Status> = {}): Status => ({
  ...base,
  check: ready,
  agent: agent(state),
  ...over,
})
const idle: Status = { ...base, check: ready }
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const feedOf = (over: Partial<AgentFeed> = {}): AgentFeed => ({
  session_id: 'sess-1',
  lines: [
    { id: 'u1', role: 'person', text: 'Keep the service names as they are.' },
    { id: 'a1', role: 'agent', text: 'Will do. The plan wants the prod compose file fixed.' },
    { id: 'a1.0', role: 'tool', text: 'edited api/worker-compose-prod.yaml +3 -3' },
  ],
  asks: [],
  ...over,
})
const answers = (feed: AgentFeed | (() => AgentFeed), more: Record<string, unknown> = {}) => ({
  ...cloudAnswers({}),
  'iii-cloud::agent::feed': typeof feed === 'function' ? feed : () => feed,
  'iii-cloud::agent::send': { session_id: 'sess-1' },
  'iii-cloud::agent::answer': { session_id: 'sess-1' },
  ...more,
})
const region = () => el.querySelector('section[aria-label^="Your agent"].iii-cloud-mini')
const pill = () => el.querySelector('.iii-cloud-mini-pill')
const box = () => el.querySelector('.iii-cloud-mini textarea') as HTMLTextAreaElement
const feedCalls = (h: Awaited<ReturnType<typeof mount>>) => h.calls.filter((c) => c.id === 'iii-cloud::agent::feed')

async function write(value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(box(), value)
    box().dispatchEvent(new Event('input', { bubbles: true }))
  })
}
const key = (k: string, shiftKey = false) =>
  act(
    async () =>
      void box().dispatchEvent(new KeyboardEvent('keydown', { key: k, shiftKey, bubbles: true, cancelable: true })),
  )

describe('the mini chat on a place that is not the Check', () => {
  it('is there with no agent: the pill "Ask your agent…", and no read of any chat', async () => {
    const h = await mount(idle, place, answers(feedOf()))
    await settle()
    expect(pill()?.textContent).toBe('Ask your agent…')
    expect(region()).toBeNull()
    expect(feedCalls(h)).toHaveLength(0)
  })

  it("opens a composer that starts the agent with the person's words; the starters are drafts that never send themselves", async () => {
    const h = await mount(idle, place, answers(feedOf()))
    await settle()
    await click(pill())
    expect(region()?.textContent).toContain('Nothing changes in your folder')
    const chips = [...el.querySelectorAll('.iii-cloud-mini-chips button')].map((b) => b.textContent)
    expect(chips).toContain('What blocks this deploy?')
    await click(btn('What blocks this deploy?'))
    expect(box().value).toContain('what blocks this environment')
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(false)
    await write('Fix the compose file and tell me what you changed')
    await click(btn('Start the agent'))
    await settle()
    const made = h.calls.find((c) => c.id === 'iii-cloud::handoff')
    // The person's own words: the agent does what they ask, and the worker does not push it on to the check.
    expect(made?.payload).toMatchObject({ kind: 'ready', own_words: true })
    expect(String(made?.payload?.text)).toContain('Fix the compose file and tell me what you changed')
    // The page sends it itself: the person already wrote it.
    expect(made?.payload).not.toHaveProperty('draft')
  })
})

describe('the mini chat on Home', () => {
  it('is there with a project selected, as on its places', async () => {
    await mount(idle, ctx({ at: 'start' }), answers(feedOf()))
    await settle()
    expect(where()).toBe('Projects')
    expect(pill()?.textContent).toBe('Ask your agent…')
  })
})

describe('the agent at work', () => {
  it('shows its steps and its last lines, and sends the composer text with Enter (Shift+Enter breaks the line)', async () => {
    const h = await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    expect(region()).toBeTruthy()
    expect([...el.querySelectorAll('.iii-cloud-steps > li')]).toHaveLength(3)
    expect(el.querySelector('.iii-cloud-mini-lines')?.textContent).toContain(
      'edited api/worker-compose-prod.yaml +3 -3',
    )
    expect(el.querySelector('.iii-cloud-mini-say[data-from=person]')?.textContent).toBe(
      'Keep the service names as they are.',
    )
    await write('Use the managed Postgres')
    await key('Enter', true)
    expect(h.calls.some((c) => c.id === 'iii-cloud::agent::send')).toBe(false)
    await key('Enter')
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::agent::send')?.payload).toEqual({
      text: 'Use the managed Postgres',
    })
    expect(box().value).toBe('')
  })

  it("a tool line that names a file opens it in the IDE, in the agent's folder", async () => {
    const st = withAgent('working')
    const h = await mount(
      st,
      place,
      answers(
        feedOf({
          lines: [{ id: 'a1.0', role: 'tool', text: 'edited the compose file', path: 'api/worker-compose-prod.yaml' }],
        }),
      ),
    )
    await settle()
    await click(el.querySelector('.iii-cloud-mini-file'))
    const dir = st.project?.workspace?.path ?? st.project?.path
    expect(h.open.mock.calls.map((c) => c[0])).toContainEqual({
      pageId: 'ide',
      context: { type: 'file', path: `${dir}/api/worker-compose-prod.yaml` },
    })
  })

  it("renders the agent's markdown with the console's renderer, not as text with asterisks", async () => {
    await mount(
      withAgent('working'),
      place,
      answers(feedOf({ lines: [{ id: 'a1', role: 'agent', text: 'Deploy **#76** to `test` failed.' }] })),
    )
    await settle()
    // The console's Markdown renders it (stubbed here as <pre data-markdown>); the person's lines stay text.
    const say = el.querySelector('.iii-cloud-mini-say[data-from=agent]')
    expect(say?.querySelector('[data-markdown]')?.textContent).toBe('Deploy **#76** to `test` failed.')
    expect(el.querySelector('.iii-cloud-mini-say[data-from=person] [data-markdown]')).toBeNull()
  })

  it("is off while it sends, and says the worker's refusal in plain words", async () => {
    let finish: (v: unknown) => void = () => undefined
    const h = await mount(
      withAgent('working'),
      place,
      answers(feedOf(), { 'iii-cloud::agent::send': () => new Promise((r) => (finish = r)) }),
    )
    await settle()
    await write('hello')
    await key('Enter')
    expect(box().disabled).toBe(true)
    await act(async () => finish({ session_id: 'sess-1' }))
    await settle()
    expect(box().disabled).toBe(false)
    const refused = Object.assign(new Error('x'), {
      code: 'NO_AGENT',
      message: 'No agent has a chat for this environment.',
    })
    await mount(withAgent('working'), place, answers(feedOf(), { 'iii-cloud::agent::send': refused }))
    await settle()
    await write('hello')
    await key('Enter')
    await settle()
    expect(el.querySelector('.iii-cloud-mini-error')?.textContent).toBe('No agent has a chat for this environment.')
    expect(h.calls.length).toBeGreaterThan(0)
  })

  it('reads the feed again every 3 s while it works', async () => {
    const h = await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    const n = feedCalls(h).length
    expect(n).toBeGreaterThan(0)
    await act(async () => void (await new Promise((r) => setTimeout(r, 3200))))
    expect(feedCalls(h).length).toBeGreaterThan(n)
  }, 10_000)
})

describe('the agent asks', () => {
  const ask = (recommended: boolean) =>
    feedOf({
      asks: [
        {
          question_id: 'q1',
          question: 'Use the managed Postgres or your own database?',
          answerable: true,
          choices: [
            { label: 'Managed Postgres', recommended },
            { label: 'My own database', recommended: false },
          ],
        },
      ],
    })
  const asking = () =>
    withAgent('waiting_for_you', { agent: { ...agent('waiting_for_you'), question_source: 'agent' } })

  it('shows its choices as buttons, only the recommended one the ink primary, and a click answers', async () => {
    const h = await mount(asking(), place, answers(ask(true)))
    await settle()
    const buttons = [...el.querySelectorAll('.iii-cloud-mini-ask button')]
    expect(buttons.map((b) => [b.textContent, b.getAttribute('data-variant')])).toEqual([
      ['Managed Postgres', 'primary'],
      ['My own database', 'secondary'],
    ])
    await click(buttons[1])
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::agent::answer')?.payload).toEqual({
      question_id: 'q1',
      choice: 'My own database',
    })
  })

  it("has every choice secondary when the agent recommends none, and answers in the person's words from the composer", async () => {
    const h = await mount(asking(), place, answers(ask(false)))
    await settle()
    expect([...el.querySelectorAll('.iii-cloud-mini-ask button')].map((b) => b.getAttribute('data-variant'))).toEqual([
      'secondary',
      'secondary',
    ])
    expect(box().placeholder).toBe('Answer in your words…')
    await write('Neither: use Neon')
    await key('Enter')
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::agent::answer')?.payload).toEqual({
      question_id: 'q1',
      text: 'Neither: use Neon',
    })
    expect(h.calls.some((c) => c.id === 'iii-cloud::agent::send')).toBe(false)
  })

  it('the page button says it asks', async () => {
    await mount(asking(), place, answers(ask(true)))
    await settle()
    // (the Overview's agent button is the page's own; the mini chat provides its state)
    expect(region()?.textContent).toContain('Asks you')
  })
})

describe('the agent is done', () => {
  const open = { ...pr, head_sha: ready.commit }
  const done = (p: Status['pr'] = open) => withAgent('done', { pr: p })

  it('is the pill "Done · PR #12", then the card of the pull request and the next action; it stays until closed', async () => {
    await mount(done(), place, answers(feedOf()))
    await settle()
    expect(pill()?.textContent).toBe('Done · PR #12')
    await click(pill())
    expect(el.querySelector('.iii-cloud-mini-card')?.textContent).toContain('Pull request #12')
    expect(btn('Merge and deploy on the Check')?.getAttribute('data-variant')).toBe('primary')
    expect(box().placeholder).toBe('Ask for more…')
    await click(el.querySelector('.iii-cloud-mini-head button[aria-label=Close]'))
    expect(region()).toBeNull()
    expect(pill()?.textContent).toBe('Ask your agent…')
  })

  it('stays across a reload, and goes when its pull request merges', async () => {
    await mount(done(), place, answers(feedOf()))
    await settle()
    expect(pill()?.textContent).toBe('Done · PR #12')
    await mount(done({ ...open, state: 'MERGED' }), place, answers(feedOf()))
    await settle()
    expect(pill()?.textContent).toBe('Ask your agent…')
    ui.panes['iii-cloud:mini:closed:ho-1'] = true
    await mount(done(), place, answers(feedOf()))
    await settle()
    expect(pill()?.textContent).toBe('Ask your agent…')
  })
})

describe('the page buttons follow the agent: on it, asks you, then the next action', () => {
  const open = { ...pr, head_sha: ready.commit }
  const labels = () => [...el.querySelectorAll('button')].map((b) => b.textContent)

  it('done with an open pull request: "Merge and deploy on the Check", never "Do it for me"', async () => {
    await mount(withAgent('done', { pr: open }), place, answers(feedOf()))
    await settle()
    expect(labels()).toContain('Merge and deploy on the Check')
    expect(labels()).not.toContain('Do it for me')
  })

  it('on the Check itself, done leaves no "Open the Check" or "Merge and deploy on the Check": its head is the next action', async () => {
    await mount(
      withAgent('done', { pr: open }),
      ctx({ at: 'deploy', env: base.project!.environment!.id }),
      answers(feedOf()),
    )
    await settle()
    const page = [...el.querySelectorAll('.iii-cloud-place button')].map((b) => b.textContent)
    expect(page).not.toContain('Open the Check')
    expect(page).not.toContain('Merge and deploy on the Check')
  })

  it('done with no pull request: "Open the Check"; closing the window gives the buttons back', async () => {
    await mount(withAgent('done'), place, answers(feedOf()))
    await settle()
    expect(labels()).toContain('Open the Check')
    expect(labels()).not.toContain('Do it for me')
    await click(pill())
    await click(el.querySelector('.iii-cloud-mini-head button[aria-label=Close]'))
    expect(labels()).toContain('Do it for me')
    expect(labels()).not.toContain('Open the Check')
  })
})

describe('the pull request that closes Done is the one this hand-off made', () => {
  const open = { ...pr, head_sha: ready.commit }
  const brief = (commit: string): Status['handoff_brief'] => ({
    ...agentStatus.handoff_brief!,
    commit,
    worktree: { path: '/w', branch: pr.head },
  })

  it('a merged pull request from another branch does not close it', async () => {
    await mount(withAgent('done', { pr: { ...open, state: 'MERGED', head: 'someone/else' } }), place, answers(feedOf()))
    await settle()
    expect(pill()?.textContent).toBe('Done')
  })

  it("one merged from the same branch before the agent began (its head is the hand-off's starting commit) does not either", async () => {
    await mount(
      withAgent('done', { pr: { ...open, state: 'MERGED' }, handoff_brief: brief(open.head_sha) }),
      place,
      answers(feedOf()),
    )
    await settle()
    expect(pill()?.textContent).toBe('Done')
    await mount(
      withAgent('done', { pr: { ...open, state: 'MERGED' }, handoff_brief: brief('0'.repeat(40)) }),
      place,
      answers(feedOf()),
    )
    await settle()
    expect(pill()?.textContent).toBe('Ask your agent…')
  })
})

describe('the deployment the agent made', () => {
  const test = { ...base.project!, environment: { ...base.project!.environment!, production: false } }
  const made = { ...DEPLOY_BASE, check_id: 'c1', created_at: T(5), outcome: 'ready' as const, status: 'ready' as const }

  it('is a card in Done, like the pull request: its number, commit and state', async () => {
    await mount(withAgent('done', { project: test, deploys: [made] }), place, answers(feedOf()))
    await settle()
    await click(pill())
    const card = el.querySelector('.iii-cloud-mini-card')
    expect(card?.textContent).toContain('Deployment #41')
    expect(card?.textContent).toContain('7a1f3b2 · Live')
  })

  it('is not there for a deployment from before the hand-off, from the console, or in production', async () => {
    for (const status of [
      withAgent('done', { project: test, deploys: [{ ...made, created_at: T(40) }] }),
      withAgent('done', { project: test, deploys: [{ ...made, check_id: null }] }),
      withAgent('done', { deploys: [made] }),
    ]) {
      await mount(status, place, answers(feedOf()))
      await settle()
      await click(pill())
      expect(el.querySelector('.iii-cloud-mini-card')).toBeNull()
    }
  })
})

describe('on a phone', () => {
  const vv = (height: number, offsetTop = 0) => {
    const l: Record<string, (() => void)[]> = {}
    const v = {
      height,
      offsetTop,
      addEventListener: (t: string, f: () => void) => (l[t] ??= []).push(f),
      removeEventListener: () => undefined,
    }
    Object.defineProperty(window, 'visualViewport', { value: v, configurable: true })
    return {
      v,
      fire: () => {
        for (const f of l.resize ?? []) f()
      },
    }
  }
  const slot = () => el.querySelector('.iii-cloud-mini-slot') as HTMLElement

  it('the sheet stays above the on-screen keyboard and shrinks to what is left', async () => {
    Object.defineProperty(window, 'innerHeight', { value: 800, configurable: true })
    const k = vv(800)
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    expect(slot().style.getPropertyValue('--iii-cloud-mini-kb')).toBe('0px')
    k.v.height = 500
    await act(async () => k.fire())
    expect(slot().style.getPropertyValue('--iii-cloud-mini-kb')).toBe('300px')
    expect(slot().style.getPropertyValue('--iii-cloud-mini-vh')).toBe('500px')
    Object.defineProperty(window, 'visualViewport', { value: undefined, configurable: true })
  })

  it("the pill sits above the page's own bottom bar, as measured; at the edge with none", async () => {
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    const shell = el.querySelector('.iii-cloud-shell') as HTMLElement
    const rect = (top: number, bottom: number) => () => ({ top, bottom }) as DOMRect
    shell.getBoundingClientRect = rect(0, 800)
    const fire = () => act(async () => void shell.dispatchEvent(new Event('scroll')))
    await fire()
    expect(slot().style.getPropertyValue('--iii-cloud-mini-lift')).toBe('0px')
    const bar = document.createElement('div')
    bar.className = 'iii-cloud-cs-bar'
    bar.getBoundingClientRect = rect(700, 800)
    await act(async () => void shell.appendChild(bar))
    await fire()
    expect(slot().style.getPropertyValue('--iii-cloud-mini-lift')).toBe('100px')
  })
})

describe('the status dot', () => {
  it('is a solid dot, not the live ring', async () => {
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    expect(el.querySelector('.iii-cloud-mini-head .iii-cloud-mini-dot')).toBeTruthy()
    expect(el.querySelector('.iii-cloud-mini-head [data-ring], .iii-cloud-mini-head .iii-cloud-mark')).toBeNull()
  })
})

describe('the full chat', () => {
  it('opens beside the page, and the mini chat becomes its pill, never nothing', async () => {
    const openScreen = vi.fn()
    const h = fakeHost(withAgent('working'), answers(feedOf()))
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(btn('Open full chat'))
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:sess-1', relativeTo: 'ext:iii-cloud', reuseBeside: true })
    expect(region()).toBeNull()
    expect(pill()).toBeTruthy()
    await click(pill())
    expect(region()).toBeTruthy()
  })
})

describe('the full chat placed beside the page by a start', () => {
  it('leaves the pill the same way once Start the agent put its chat there', async () => {
    await mount(idle, place, answers(feedOf()))
    await settle()
    await click(pill())
    await write('Fix the compose file')
    await click(btn('Start the agent'))
    await settle()
    expect(region()).toBeNull()
    expect(pill()).toBeTruthy()
  })
})

describe('the full chat placed beside the page by a draft chat', () => {
  it('leaves the pill when the start moved a new chat beside the page', async () => {
    const openScreen = vi.fn()
    const h = fakeHost(idle, answers(feedOf()))
    Object.assign(h.host.chat as object, { openDraft: () => 'draft-1', requestWorkingDirectoryChange: () => true })
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(pill())
    await write('Fix the compose file')
    await click(btn('Start the agent'))
    await settle()
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:draft-1', relativeTo: 'ext:iii-cloud' })
    expect(region()).toBeNull()
    expect(pill()).toBeTruthy()
  })
})

describe('the unread dot', () => {
  // The feed grows while the window is a pill: the pill reads it every 10 s.
  const grows = async (seen: string | null) => {
    ui.panes['iii-cloud:mini:seen:sess-1'] = seen
    let now = feedOf()
    await mount(
      withAgent('working'),
      place,
      answers(() => now),
    )
    await settle()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await click(btn('Minimize'))
    now = feedOf({ lines: [...feedOf().lines, { id: 'a2', role: 'agent', text: 'Done with the file.' }] })
    await act(async () => void (await vi.advanceTimersByTimeAsync(10_100)))
    vi.useRealTimers()
  }

  it('shows when a line newer than the last one seen arrives while it is a pill, and opening the window marks it seen', async () => {
    await grows(null)
    expect(el.querySelector('.iii-cloud-mini-unread')).toBeTruthy()
    await click(pill())
    await click(btn('Minimize'))
    expect(el.querySelector('.iii-cloud-mini-unread')).toBeNull()
  })

  it('is not there while the window is open, and not on the first read of a chat', async () => {
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    expect(el.querySelector('.iii-cloud-mini-unread')).toBeNull()
    await click(btn('Minimize'))
    expect(pill()).toBeTruthy()
    expect(el.querySelector('.iii-cloud-mini-unread')).toBeNull()
  })
})
