// The mini chat: one small window on every project place. No agent: a pill and a composer that starts one; at
// work: its steps, its last lines and the composer; asking: the question with its choices; done: what it made and
// the next action. It is only its pill while the full chat is open beside the page.

import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { act } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { CloudPage } from '../CloudPage'
import { createCloudRenderer } from '../cards'
import { agent, agentStatus, base, DEPLOY_BASE, pr, ready, signedOut, T } from '../fixtures/base'
import { openChatFor } from '../handoff'
import { hubOf } from '../hub'
import { drafts, PUSH_ID } from '../model'
import type { AgentFeed, AgentRun, HeldCall, Sends, Status } from '../types'
import { ui } from './hooks-mock'
import { fakeHost } from './host'
import { btn, click, cloudAnswers, ctx, el, flush, mount, root, usePage, windowOpen } from './util'

usePage()
beforeEach(() => windowOpen('ho-1'))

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
/** The pill's words, without its key hint. */
const pillWords = () => pill()?.textContent?.replace(/A$/, '')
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
    expect(pillWords()).toBe('Ask your agent…')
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
    expect(box().value).toContain('What blocks this environment')
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(false)
    await write('Fix the compose file and tell me what you changed')
    await click(btn('Start the agent'))
    await settle()
    // The worker reads the words (only "fix" words fix) with where the person is; the page never picks a fix itself.
    const made = h.calls.find((c) => c.id === 'iii-cloud::handoff')
    expect(made?.payload).toEqual({
      kind: 'ask',
      text: 'Fix the compose file and tell me what you changed',
      context: { place: 'overview' },
    })
    expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(false)
  })
})

describe('where an agent does not exist yet', () => {
  it('shows no agent after sign-out', async () => {
    const draft = Symbol('draft')
    drafts.add(draft)
    try {
      const signedOutHost = await mount({ ...idle, connection: signedOut }, place, answers(feedOf()))
      await settle()
      expect(pill()).toBeNull()
      expect(region()).toBeNull()
      expect(feedCalls(signedOutHost)).toEqual([])
    } finally {
      drafts.delete(draft)
    }
  })

  it('shows no agent on a stale environment route', async () => {
    const staleRouteHost = await mount(idle, ctx({ at: 'env', env: 'another-environment' }), answers(feedOf()))
    await settle()
    expect(pill()).toBeNull()
    expect(region()).toBeNull()
    expect(feedCalls(staleRouteHost)).toEqual([])
  })

  it('shows no agent while the selected check still belongs elsewhere', async () => {
    const staleCheck = { ...idle, check: { ...ready, environment_id: 'another-environment' } }
    const staleCheckHost = await mount(staleCheck, place, answers(feedOf()))
    await settle()
    expect(pill()).toBeNull()
    expect(region()).toBeNull()
    expect(feedCalls(staleCheckHost)).toEqual([])
  })

  it('does not show an agent record from another project', async () => {
    const status = withAgent('working', {
      agent: { ...agent('working'), cloud_project_id: 'another-project' },
    })
    const h = await mount(status, place, answers(feedOf()))
    await settle()
    expect(pill()).toBeNull()
    expect(region()).toBeNull()
    expect(feedCalls(h)).toEqual([])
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
      handoff_id: 'ho-1',
      text: 'Use the managed Postgres',
      context: { place: 'overview' },
    })
    expect(box().value).toBe('')
  })

  it('what they asked for of another deployment waits for this one, and the chat says so (D-168)', async () => {
    const env = base.project!.environment!.id
    let fixes: unknown[] = []
    const status = { account: 'connected', read_at: null, iii_version: null, folders: [] }
    await mount(
      withAgent('working'),
      place,
      answers(feedOf(), {
        'iii-cloud::project::status': () => ({ ...status, fixes }),
        'iii-cloud::agent::send': () => {
          const waits_for = { handoff_id: 'ho-1', position: 1, asks: false }
          fixes = [
            { handoff_id: 'h8', session_id: '', environment_id: env, deployment_id: 'd8', deployment_number: 8 },
          ].map((f) => ({ ...f, state: 'starting', why: null, waits_for }))
          return { session_id: 'sess-1', intent: 'fix' }
        },
      }),
    )
    await settle()
    expect(region()?.textContent).not.toContain('next in line')
    await write('Fix #8 too')
    await key('Enter')
    await settle()
    expect(region()?.textContent).toContain('Fix #8: next in line')
  })

  it("a function call line that names a file opens it in the IDE, in the agent's folder", async () => {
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

  it('reads the feed again every 8 s at the latest while it works, for the hand-off it shows', async () => {
    const h = await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    const n = feedCalls(h).length
    expect(n).toBeGreaterThan(0)
    expect(feedCalls(h)[0].payload).toEqual({ handoff_id: 'ho-1' })
    await act(async () => void (await new Promise((r) => setTimeout(r, 8200))))
    expect(feedCalls(h).length).toBeGreaterThan(n)
  }, 15_000)

  it('reads the feed at once when the worker publishes a change of the agent', async () => {
    let st = withAgent('working')
    const h = await mount(() => st, place, answers(feedOf()))
    await settle()
    const n = feedCalls(h).length
    st = withAgent('working', { agent: { ...agent('working'), steps: 9 } })
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await settle()
    expect(feedCalls(h).length).toBeGreaterThan(n)
  })
})

describe('the agent asks', () => {
  const ask = (recommended: boolean) =>
    feedOf({
      asks: [
        {
          question_id: 'q1',
          question: 'Use the managed Postgres or your own database?',

          choices: [
            { label: 'Managed Postgres', recommended },
            { label: 'My own database', recommended: false },
          ],
        },
      ],
    })
  const asking = () =>
    withAgent('waiting_for_you', { agent: { ...agent('waiting_for_you'), question_source: 'agent' } })

  it('shows its choices as outline buttons (b09), none filled, and a click answers', async () => {
    const h = await mount(asking(), place, answers(ask(true)))
    await settle()
    const buttons = [...el.querySelectorAll('.iii-cloud-mini-ask button')]
    // The agent's preferred choice says so.
    expect(buttons.map((b) => [b.textContent, b.getAttribute('data-variant')])).toEqual([
      ['Managed PostgresRecommended', 'secondary'],
      ['My own database', 'secondary'],
    ])
    await click(buttons[1])
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::agent::answer')?.payload).toEqual({
      handoff_id: 'ho-1',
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
      handoff_id: 'ho-1',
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
  beforeEach(() => void (ui.panes = {}))
  const open = { ...pr, head_sha: ready.commit }
  const done = (p: Status['pr'] = open) => withAgent('done', { pr: p })

  it('is the pill "Done · PR #12", then the card of the pull request and the next action; it stays until closed', async () => {
    await mount(done(), place, answers(feedOf()))
    await settle()
    expect(pillWords()).toBe('Done · PR #12')
    await click(pill())
    expect(el.querySelector('.iii-cloud-mini-card')?.textContent).toContain('Pull request #12')
    expect(btn('Merge and deploy on the Check')?.getAttribute('data-variant')).toBe('primary')
    expect(box().placeholder).toBe('Ask for more…')
    await click(el.querySelector('.iii-cloud-mini-head button[aria-label=Close]'))
    expect(region()).toBeNull()
    expect(pillWords()).toBe('Ask your agent…')
  })

  it('stays across a reload, and goes when its pull request merges', async () => {
    await mount(done(), place, answers(feedOf()))
    await settle()
    expect(pillWords()).toBe('Done · PR #12')
    await mount(done({ ...open, state: 'MERGED' }), place, answers(feedOf()))
    await settle()
    expect(pillWords()).toBe('Ask your agent…')
    ui.panes['iii-cloud:mini:closed'] = { 'ho-1': true }
    await mount(done(), place, answers(feedOf()))
    await settle()
    expect(pillWords()).toBe('Ask your agent…')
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

  it('on the Check itself, done leaves no "Open the check" or "Merge and deploy on the Check": its head is the next action', async () => {
    await mount(
      withAgent('done', { pr: open }),
      ctx({ at: 'deploy', env: base.project!.environment!.id }),
      answers(feedOf()),
    )
    await settle()
    const page = [...el.querySelectorAll('.iii-cloud-place button')].map((b) => b.textContent)
    expect(page).not.toContain('Open the check')
    expect(page).not.toContain('Merge and deploy on the Check')
  })

  it('done with no pull request: "Open the check"; closing the window gives the buttons back', async () => {
    ui.panes = {}
    await mount(withAgent('done'), place, answers(feedOf()))
    await settle()
    expect(labels()).toContain('Open the check')
    expect(labels()).not.toContain('Do it for me')
    await click(pill())
    await click(el.querySelector('.iii-cloud-mini-head button[aria-label=Close]'))
    expect(labels()).toContain('Do it for me')
    expect(labels()).not.toContain('Open the check')
  })

  it('done with its work live: nothing of it is a next step, and the pill is ready for the next one (D-130)', async () => {
    ui.panes = {}
    const live = withAgent('done')
    await mount({ ...live, agent: { ...live.agent!, went_up: true } }, place, answers(feedOf()))
    await settle()
    expect(labels()).not.toContain('Open the check')
    expect(pillWords()).toBe('Ask your agent…')
  })
})

describe('the pull request that closes Done is the one this hand-off made', () => {
  beforeEach(() => void (ui.panes = {}))
  const open = { ...pr, head_sha: ready.commit }
  const brief = (commit: string): Status['handoff_brief'] => ({
    ...agentStatus.handoff_brief!,
    commit,
    worktree: { path: '/w', branch: pr.head },
  })

  it('a merged pull request from another branch does not close it', async () => {
    await mount(withAgent('done', { pr: { ...open, state: 'MERGED', head: 'someone/else' } }), place, answers(feedOf()))
    await settle()
    expect(pillWords()).toBe('Done')
  })

  it("one merged from the same branch before the agent began (its head is the hand-off's starting commit) does not either", async () => {
    await mount(
      withAgent('done', { pr: { ...open, state: 'MERGED' }, handoff_brief: brief(open.head_sha) }),
      place,
      answers(feedOf()),
    )
    await settle()
    expect(pillWords()).toBe('Done')
    await mount(
      withAgent('done', { pr: { ...open, state: 'MERGED' }, handoff_brief: brief('0'.repeat(40)) }),
      place,
      answers(feedOf()),
    )
    await settle()
    expect(pillWords()).toBe('Ask your agent…')
  })
})

describe('the deployment the agent made', () => {
  beforeEach(() => void (ui.panes = {}))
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
    const pane = vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 390, 800))
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    expect(slot().style.getPropertyValue('--iii-cloud-mini-kb')).toBe('0px')
    k.v.height = 500
    await act(async () => k.fire())
    expect(slot().style.getPropertyValue('--iii-cloud-mini-kb')).toBe('300px')
    expect(slot().style.getPropertyValue('--iii-cloud-mini-vh')).toBe('500px')
    pane.mockRestore()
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
    expect(el.querySelector('.iii-cloud-mini-head .cl-pill .cl-dot')).toBeTruthy()
    expect(el.querySelector('.iii-cloud-mini-head [data-ring], .iii-cloud-mini-head .iii-cloud-mark')).toBeNull()
  })
})

describe('the full chat', () => {
  it('opens beside the page, and the mini chat is its pill until the person opens it (M19)', async () => {
    const openScreen = vi.fn()
    const h = fakeHost(withAgent('working'), answers(feedOf()))
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(btn('Open full chat'))
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:sess-1', relativeTo: 'ext:iii-cloud', reuseBeside: true })
    expect(region()).toBeNull()
    // A press on the page is no wish to read the same conversation twice.
    await act(
      async () => void el.querySelector('.iii-cloud-shell')?.dispatchEvent(new Event('pointerdown', { bubbles: true })),
    )
    expect(region()).toBeNull()
    await click(pill())
    expect(region()).toBeTruthy()
  })

  it('a fix that opens its chat beside the page leaves the window folded, for the hand-off it begins too (M19)', async () => {
    let status: Status = withAgent('done')
    const h = fakeHost(() => status, answers(feedOf()))
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = vi.fn()
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    expect(region()).toBeTruthy()
    await act(async () => void openChatFor(h.host, 'sess-2'))
    expect(region()).toBeNull()
    status = { ...status, agent: { ...agent('working'), handoff_id: 'ho-2', session_id: 'sess-2' } }
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await settle()
    expect(region()).toBeNull()
    expect(pill()).toBeTruthy()
  })
})

describe('the full chat on a phone', () => {
  it('leaves the sheet where it is: nothing may have opened', async () => {
    ui.narrow = true
    const openScreen = vi.fn()
    const h = fakeHost(withAgent('working'), answers(feedOf()))
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    ui.panes[keyOf] = { 'ho-1': true }
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(btn('Open full chat'))
    delete ui.panes[keyOf]
    expect(openScreen).toHaveBeenCalled()
    expect(region()).toBeTruthy()
    ui.narrow = false
  })
})

describe('a start with no model to run it on', () => {
  // The worker starts a question's chat on the model of the person's newest chat, under its read-only policy. With
  // none, nothing goes through the console's own send: the words stay, and the page says how to give it a model.
  it('sends nothing, keeps the words, and asks again through the worker once there is a model', async () => {
    const openScreen = vi.fn()
    const openDraft = vi.fn(() => 'draft-1')
    const openPalette = vi.fn()
    let model = false
    const h = fakeHost(
      idle,
      answers(feedOf(), {
        'iii-cloud::handoff': () =>
          model ? { id: 'ho-1', marker: 'm', delivered: true, session_id: 's-new' } : { id: 'ho-1', marker: 'm' },
      }),
    )
    Object.assign(h.host.chat as object, { openDraft, requestWorkingDirectoryChange: () => true })
    Object.assign(h.host as object, { palette: { open: openPalette } })
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(pill())
    await write('Why does the deploy wait?')
    await click(btn('Start the agent'))
    await settle()
    expect(h.compose).not.toHaveBeenCalled()
    expect(openDraft).not.toHaveBeenCalled()
    expect(openScreen).not.toHaveBeenCalled()
    expect(box().value).toBe('Why does the deploy wait?')
    expect(el.querySelector('.iii-cloud-mini-error')?.textContent).toBe(
      'Not sent: set up a model in the Harness, then send this again. Check and deploy stay available.',
    )
    expect(el.textContent).toContain('Set up a model for your agent')
    await click(btn('Set up models'))
    expect(openPalette).toHaveBeenCalledWith({ query: 'Set up models and keys' })
    expect(openDraft).not.toHaveBeenCalled()
    model = true
    await click(btn('Ask again'))
    await settle()
    const asks = h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload)
    expect(asks).toHaveLength(2)
    expect(asks[1]).toEqual(asks[0])
    expect(el.textContent).not.toContain('Set up a model for your agent')
    expect(h.compose).not.toHaveBeenCalled()
  })

  it('a chat that did not take the message is not "sent": the words stay, with why', async () => {
    const h = await mount(
      idle,
      place,
      answers(feedOf(), { 'iii-cloud::handoff': { id: 'ho-1', marker: 'm', delivered: false, session_id: 's-old' } }),
    )
    await settle()
    await click(pill())
    await write('Why does the deploy wait?')
    await click(btn('Start the agent'))
    await settle()
    expect(h.compose).not.toHaveBeenCalled()
    expect(box().value).toBe('Why does the deploy wait?')
    expect(el.querySelector('.iii-cloud-mini-error')?.textContent).toBe(
      "Your agent's chat didn't take the message. Try again, or open the full chat.",
    )
  })

  // Words that say to fix a deployment go with that fix, which waits for its turn: the person writes nothing again.
  it.each([false, true])('a fix that waits behind the agent has the words (a question open: %s)', async (asks) => {
    const openScreen = vi.fn()
    const waits = { id: 'ho-2', marker: 'm', delivered: false, sent: false, waits: true, session_id: 's-old' }
    const h = fakeHost(idle, answers(feedOf(), { 'iii-cloud::handoff': { ...waits, asks } }))
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(pill())
    await write('Fix it, and keep the timeout.')
    await click(btn('Start the agent'))
    await settle()
    expect(openScreen).toHaveBeenCalledTimes(asks ? 1 : 0)
    // The chat with the question is beside the page: the window is its pill.
    if (asks) await click(pill())
    expect(box().value).toBe('')
    expect(el.querySelector('.iii-cloud-mini-error')).toBeNull()
  })

  it('an agent with a question open gets nothing new: the words stay, and its chat opens to answer it', async () => {
    const openScreen = vi.fn()
    const h = fakeHost(
      idle,
      answers(feedOf(), { 'iii-cloud::handoff': { id: 'ho-1', marker: 'm', asks: true, session_id: 's-old' } }),
    )
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(pill())
    await write('Why does the deploy wait?')
    await click(btn('Start the agent'))
    await settle()
    expect(box().value).toBe('Why does the deploy wait?')
    expect(el.querySelector('.iii-cloud-mini-error')?.textContent).toBe(
      'Not sent: your agent has a question open. Answer it in its chat first.',
    )
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:s-old', relativeTo: 'ext:iii-cloud', reuseBeside: true })
  })
})

describe('the unread dot', () => {
  // The feed grows while the window is a pill: the pill reads it every 20 s at the latest.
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
    await act(async () => void (await vi.advanceTimersByTimeAsync(20_100)))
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

// S3: the window never hides the page's main action, and the person can always answer, or is sent to where they can.
const keyOf = 'iii-cloud:mini:open'
const asking = () => withAgent('waiting_for_you', { agent: { ...agent('waiting_for_you'), question_source: 'agent' } })
const oneAsk = (over: Partial<AgentFeed['asks'][number]> = {}) => ({
  question_id: 'q1',
  question: 'Use the managed Postgres or your own database?',

  choices: [
    { label: 'Managed Postgres', description: "iii cloud's own, nothing to run", recommended: true },
    { label: 'My own database', recommended: false },
  ],
  ...over,
})

describe('open or minimized is kept per hand-off (UX-04)', () => {
  // D-88: it opened over what the person was using, and covered it.
  it('a new hand-off opens the window by itself only on the Check, in its own column; elsewhere it is the pill', async () => {
    ui.panes = {}
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    expect(region()).toBeNull()
    expect(pillWords()).toContain('Working')
    const envId = base.project!.environment!.id
    await mount(withAgent('working'), ctx({ at: 'deploy', env: envId }, 2), answers(feedOf()))
    await settle()
    expect(region()).toBeTruthy()
    expect((el.querySelector('.iii-cloud-shell') as HTMLElement).dataset.dock).toBe('')
  })

  it('an agent that goes back to work leaves the window as the person left it', async () => {
    ui.panes[keyOf] = { 'ho-1': false }
    let st = withAgent('waiting')
    const h = await mount(() => st, place, answers(feedOf()))
    await settle()
    st = withAgent('working')
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await settle()
    expect(region()).toBeNull()
  })

  it("the window the person wrote in stays open when it becomes the hand-off's", async () => {
    ui.panes = {}
    let st = idle
    const h = await mount(() => st, place, answers(feedOf()))
    await settle()
    await click(pill())
    st = withAgent('working')
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await settle()
    expect(region()?.textContent).toContain('Working')
  })

  it('on a phone it starts as the pill, and a question badges it', async () => {
    ui.panes = {}
    ui.narrow = true
    await mount(asking(), place, answers(feedOf({ asks: [oneAsk()] })))
    await settle()
    ui.narrow = false
    expect(region()).toBeNull()
    expect(pillWords()).toContain('Asks you')
    expect(el.querySelector('.iii-cloud-mini-unread')).toBeTruthy()
  })
})

describe("a call that waits for the person's OK (D-88)", () => {
  const call: HeldCall = {
    session_id: 'sess-1',
    function_call_id: 'fc-1',
    pending_at: 1_766_400_000_000,
    function_id: 'shell::fs::rm',
  }
  /** What the approval gate keeps of it, which only the person may read. */
  const pending = {
    ...call,
    namespace: 'default',
    implicit_namespace: 'default',
    kind: 'function',
    words: 'Delete testes/dist, with everything in it',
    words_cut: false,
  }
  const GET = 'approval::get-pending'
  const gate = (over: Partial<typeof pending> & { words?: string } = {}, own: Record<string, unknown> = {}) =>
    answers(feedOf(), { [GET]: { pending: { ...pending, ...over } }, ...own })
  const held = (over: Partial<HeldCall> = {}, run: Partial<AgentRun> = {}): Status =>
    withAgent('waiting_for_you', {
      agent: {
        ...agent('waiting_for_you'),
        question: null,
        question_source: 'approval',
        approval: { ...call, ...over },
        ...run,
      },
    })
  const labels = () =>
    [...(el.querySelector('.iii-cloud-mini-ask')?.querySelectorAll('button') ?? [])].map((b) => b.textContent)
  const resolved = (h: { calls: { id: string; payload?: unknown }[] }) =>
    h.calls.filter((c) => c.id === 'approval::resolve').map((c) => c.payload)

  it('says it waits, never "Working", in the pill and in the window, with what would be done and the answers', async () => {
    ui.panes = {}
    const h = await mount(held(), place, gate())
    await settle()
    expect(h.calls.filter((c) => c.id === GET).map((c) => c.payload)).toEqual([
      { session_id: 'sess-1', function_call_id: 'fc-1' },
    ])
    expect(pillWords()).toBe('Waits for your OK')
    expect(el.querySelector('.iii-cloud-mini-unread')).toBeTruthy()
    await click(pill())
    await settle()
    expect(region()?.querySelector('.iii-cloud-mini-word')?.textContent).toBe('Waits for your OK')
    expect(region()?.textContent).toContain('Your agent wants to delete testes/dist, with everything in it.')
    expect(region()?.textContent).not.toContain('Working')
    expect(labels()).toEqual(['Approve', 'Deny'])
  })

  // The agent reads before it fixes, or answers a question: a held call waits all the same.
  it.each([
    ['its first reading turn', { kind: 'live_fix', intent: 'investigate', studying: true }],
    ['a question', { kind: 'ask', intent: 'ask' }],
    ['a failed deployment', { kind: 'deploy_fix' }],
  ] as [string, Partial<AgentRun>][])('says so in %s too', async (_, run) => {
    await mount(held({}, run), place, gate())
    await settle()
    expect(region()?.querySelector('.iii-cloud-mini-word')?.textContent).toBe('Waits for your OK')
    expect(labels()).toEqual(['Approve', 'Deny'])
  })

  it.each([
    ['Approve', 'allow', 'Approved. Your agent goes on.'],
    ['Deny', 'deny', "Denied. Your agent is told, and doesn't do it."],
  ])('%s answers the hold that was read, as the chat does', async (label, decision, said) => {
    const h = await mount(held(), place, gate({}, { 'approval::resolve': { resolved: true } }))
    await settle()
    await click(btn(label))
    await settle()
    expect(resolved(h)).toEqual([
      { session_id: 'sess-1', function_call_id: 'fc-1', decision, pending_at: call.pending_at },
    ])
    expect(region()?.textContent).toContain(said)
    expect(labels()).toEqual([])
  })

  it('a hold that is gone decides nothing, and says so', async () => {
    await mount(held(), place, gate({}, { 'approval::resolve': { resolved: false } }))
    await settle()
    await click(btn('Approve'))
    await settle()
    expect(region()?.textContent).toContain('Nothing was decided')
    expect(region()?.textContent).not.toContain('Approved')
    expect(labels()).toEqual(['Approve', 'Deny'])
  })

  it('a hold answered before says how, when the gate knows', async () => {
    await mount(held(), place, gate({}, { 'approval::resolve': { resolved: false, standing: 'ran' } }))
    await settle()
    await click(btn('Deny'))
    await settle()
    expect(region()?.textContent).toContain('It was already approved, and it ran.')
    expect(region()?.textContent).not.toContain('Nothing was decided')
  })

  const sends: Sends = {
    title: 'Send Fix #10 to GitHub and open its pull request',
    undo: 'It makes a branch and a pull request, which can be closed. Nothing goes live.',
    changes: [
      { what: 'Adds the comma', files: [{ file: 'workers/api/brindes.py' }], tested: 'no' },
      { files: [{ file: 'extra.py' }] },
    ],
    repository: 'ada/loja-api',
    branch: 'iii-cloud/ready-production-69164-3',
    message: 'Add the comma\n\nSame cause.',
  }

  it('a sending says what changes and what can be taken back; where it goes is one press away', async () => {
    const said = { ...pending, function_id: PUSH_ID, words: sends.title, words_cut: true, sends }
    await mount(held({ function_id: PUSH_ID }), place, gate(said as never))
    await settle()
    const card = el.querySelector('.iii-cloud-mini-ask')
    expect(card?.textContent).toContain('Your agent wants to send Fix #10 to GitHub and open its pull request.')
    expect([...(card?.querySelectorAll('li') ?? [])].map((li) => li.textContent)).toEqual([
      'Adds the comma · workers/api/brindes.py · Not tested',
      'Also changes, with no word of the agent · extra.py',
    ])
    expect(card?.textContent).toContain(sends.undo)
    const more = card?.querySelector('details')
    expect(more?.open).toBe(false)
    expect(more?.textContent).toContain('Branchiii-cloud/ready-production-69164-3')
    expect(more?.textContent).toContain('Same cause.')
    // All of it is here: nothing leads away to read the rest.
    expect(labels()).toEqual(['Approve', 'Deny'])
  })

  it('the commits of the person go by their names, with no message for a commit that is not made (D-236)', async () => {
    const commits = {
      ...sends,
      title: 'Send your commit “Set the default lead time” to GitHub and open its pull request',
      changes: [{ what: 'Set the default lead time', yours: true, files: [{ file: 'workers/api/frete.py' }] }],
      message: undefined,
    }
    const said = { ...pending, function_id: PUSH_ID, words: commits.title, words_cut: true, sends: commits }
    await mount(held({ function_id: PUSH_ID }), place, gate(said as never))
    await settle()
    const card = el.querySelector('.iii-cloud-mini-ask')
    expect(card?.textContent).toContain('wants to send your commit “Set the default lead time” to GitHub')
    expect([...(card?.querySelectorAll('li') ?? [])].map((li) => li.textContent)).toEqual([
      'Set the default lead time · workers/api/frete.py',
    ])
    expect(card?.querySelector('details')?.textContent).toContain('Branch')
    expect(card?.textContent).not.toContain('Commit message')
  })

  it('the full chat shows the same in place of the arguments', async () => {
    const message = { id: 'm1', role: 'function-call', functionId: PUSH_ID, pendingApproval: true, createdAt: 0 }
    const input = { repository: 'ada/loja-api', branch: 'b', files: ['a.py'], message: 'Fix', handoff_id: 'h1' }
    const shown = async (answer: unknown, id: string) => {
      const h = fakeHost(held(), answers(feedOf(), { [GET]: answer }))
      const m = { ...message, input, sessionId: 'sess-1', functionCallId: id } as unknown as FunctionCallMessage
      await act(async () => root.render(createCloudRenderer(h.host).tryRenderPreview?.(m) as never))
      await settle()
      return el.textContent ?? ''
    }
    const text = await shown({ pending: { ...pending, sends } }, 'fc-1')
    expect(text).toContain(sends.title)
    expect(text).toContain('Adds the comma · workers/api/brindes.py · Not tested')
    expect(text).not.toMatch(/handoff_id|cause_found|\{/)
    // A machine from before does not write it: the call's own files, branch and message.
    const older = await shown({ pending }, 'fc-2')
    expect(older).toContain('Send a fix to GitHub')
    expect(older).toContain('a.py')
    expect(older).not.toContain('handoff_id')
    const renderer = createCloudRenderer(fakeHost(held()).host)
    expect(renderer.isMatch(PUSH_ID)).toBe(true)
    expect(renderer.rowSummary?.({ ...message, input } as FunctionCallMessage)?.title).toBe('Send a fix to GitHub')
    const other = { ...message, functionId: 'iii-cloud::check', input } as FunctionCallMessage
    expect([renderer.tryRenderPreview?.(other), renderer.rowSummary?.(other)]).toEqual([null, null])
  })

  it('the chat has the rest: beside Approve when the words are not all of it, in its place when there are none', async () => {
    const show = async (over: Partial<HeldCall>, read: unknown, id: number) => {
      const h = fakeHost(held(over), answers(feedOf(), { [GET]: read }))
      const openConversation = vi.fn()
      Object.assign(h.host.chat as object, { openConversation })
      await act(async () =>
        root.render(
          <CloudPage key={id} host={h.host} panelSide="right" tabId="t" onRequestClose={vi.fn()} {...place} />,
        ),
      )
      await settle()
      return openConversation
    }
    const opened = await show({ session_id: 'sess-sub' }, { pending: { ...pending, words_cut: true } }, 1)
    expect(labels()).toEqual(['Approve', 'See all of it', 'Deny'])
    await click(btn('See all of it'))
    expect(opened).toHaveBeenCalledWith('sess-sub')
    const { words: _, ...older } = pending
    const refused = Object.assign(new Error('The gate is not running.'), { code: 'function_not_found' })
    for (const [i, read] of [{ pending: older }, null, refused].entries()) {
      await show({}, read, 2 + i)
      expect(region()?.textContent).toContain('Your agent wants to call shell::fs::rm.')
      expect(labels()).toEqual(['Open chat', 'Deny'])
    }
    // An older worker does not name the function either.
    await show({ function_id: undefined }, null, 9)
    expect(region()?.textContent).toContain('Your agent wants to do something that needs your OK.')
    expect(el.textContent).not.toContain('undefined')
  })

  it('offers no answer before it knows what it is to', async () => {
    let tell: (v: unknown) => void = () => undefined
    await mount(held(), place, gate({}, { [GET]: () => new Promise((r) => (tell = r)) }))
    await settle()
    expect(region()?.textContent).toContain('Reading what it would do')
    expect(labels()).toEqual([])
    await act(async () => tell({ pending }))
    await settle()
    expect(labels()).toEqual(['Approve', 'Deny'])
  })

  it('a call that runs elsewhere says where, and the OK carries it; the hold answered is the one that was read', async () => {
    const h = await mount(
      held(),
      place,
      gate({ namespace: 'laptop', pending_at: 7 }, { 'approval::resolve': { resolved: true } }),
    )
    await settle()
    expect(region()?.textContent).toContain('delete testes/dist, with everything in it, in laptop.')
    await click(btn('Approve'))
    await settle()
    expect(resolved(h)).toEqual([
      { session_id: 'sess-1', function_call_id: 'fc-1', decision: 'allow', pending_at: 7, namespace: 'laptop' },
    ])
  })
})

describe('a question the person can always answer, or is sent to where they can (GP-02, N2)', () => {
  it('an ask with several questions is answered here, together: picks per question, the rest skipped', async () => {
    const grouped = oneAsk({
      header: 'Database',
      more: [
        {
          header: 'Workers',
          question: 'Which workers deploy?',
          multi_select: true,
          choices: [
            { label: 'api', recommended: true },
            { label: 'jobs', recommended: false },
          ],
        },
        { header: 'Region', question: 'Which region?', choices: [{ label: 'eu', recommended: false }] },
      ],
    })
    const h = await mount(asking(), place, answers(feedOf({ asks: [grouped] })))
    await settle()
    const card = el.querySelector('.iii-cloud-mini-ask')
    expect(card?.querySelectorAll('fieldset')).toHaveLength(3)
    expect(card?.textContent).toContain('Which workers deploy?')
    expect(card?.textContent).toContain('Pick any')
    expect(box().disabled).toBe(true)
    expect(box().placeholder).toBe('Answer the questions above')
    const send = () => btn('Send answers') as HTMLButtonElement
    expect(send().disabled).toBe(true)
    const choice = (label: string) =>
      [...el.querySelectorAll<HTMLButtonElement>('.iii-cloud-mini-choice')].find((b) =>
        b.textContent?.startsWith(label),
      ) as HTMLButtonElement
    await click(choice('My own database'))
    await click(choice('Managed Postgres'))
    await click(choice('api'))
    await click(choice('jobs'))
    await click(choice('jobs'))
    expect(choice('Managed Postgres').getAttribute('aria-pressed')).toBe('true')
    expect(choice('My own database').getAttribute('aria-pressed')).toBe('false')
    await click(send())
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::agent::answer')?.payload).toEqual({
      handoff_id: 'ho-1',
      question_id: 'q1',
      answers: [
        { header: 'Database', choice: 'Managed Postgres' },
        { header: 'Workers', choices: ['api'] },
        { header: 'Region', skipped: true },
      ],
    })
  })

  it('when the feed has no ask at all, the card still sends the person to the full chat and Enter sends nothing', async () => {
    const h = await mount(asking(), place, answers(feedOf()))
    await settle()
    expect(el.querySelector('.iii-cloud-mini-ask')?.textContent).toContain('Your agent asks')
    expect(box().disabled).toBe(true)
    expect(h.calls.some((c) => c.id === 'iii-cloud::agent::send')).toBe(false)
  })

  it("says it can't read the agent's chat after a few failed reads, with Open full chat", async () => {
    const h = fakeHost(
      withAgent('working'),
      answers(() => {
        throw new Error('down')
      }),
    )
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = vi.fn()
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    expect(el.textContent).not.toContain("Can't read your agent's chat")
    // Reads at 0 s, 8 s and 16 s fail.
    await act(async () => void (await new Promise((r) => setTimeout(r, 16_400))))
    expect(el.querySelector('.iii-cloud-mini')?.textContent).toContain("Can't read your agent's chat right now.")
    expect(el.querySelector('.iii-cloud-mini-body button')?.textContent).toBe('Open full chat')
  }, 25_000)
})

describe('the ask card (UX-10, GP-04, GP-11, GP-18)', () => {
  it('does not cut a long question: it is clamped with "Show all"', async () => {
    const long = 'Which database should the service use? '.repeat(20).trim()
    // jsdom has no layout: the text is "cut" when the test says it is.
    const cut = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(120)
    await mount(asking(), place, answers(feedOf({ asks: [oneAsk({ question: long })] })))
    await settle()
    cut.mockRestore()
    const p = el.querySelector('.iii-cloud-mini-ask > p') as HTMLElement
    expect(p.textContent).toBe(long)
    expect(p.hasAttribute('data-clamped')).toBe(true)
    await click(btn('Show all'))
    expect(p.hasAttribute('data-clamped')).toBe(false)
    expect(btn('Show less')).toBeTruthy()
  })

  it('a choice shows its description as a second line, not a title; the card is a status', async () => {
    await mount(asking(), place, answers(feedOf({ asks: [oneAsk()] })))
    await settle()
    const b = el.querySelector('.iii-cloud-mini-choice') as HTMLElement
    expect(b.querySelector('small')?.textContent).toBe("iii cloud's own, nothing to run")
    expect(b.hasAttribute('title')).toBe(false)
    expect(el.querySelector('.iii-cloud-mini-ask')?.getAttribute('role')).toBe('status')
  })

  it('says "Answer sent" after a pick, keyed by the question, and "1 of 2" with two open', async () => {
    let now = feedOf({ asks: [oneAsk(), oneAsk({ question_id: 'q2', question: 'Which region?' })] })
    const h = await mount(
      asking(),
      place,
      answers(() => now),
    )
    await settle()
    expect(el.querySelector('.iii-cloud-mini-asklead')?.textContent).toContain('1 of 2')
    await click(el.querySelector('.iii-cloud-mini-choice'))
    now = feedOf()
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::agent::answer')?.payload).toMatchObject({ question_id: 'q1' })
    expect(el.querySelector('.iii-cloud-mini-ask')?.textContent).toContain('Answer sent')
    expect(el.querySelector('.iii-cloud-mini-choice')).toBeNull()
  })

  it('a newer question is not hidden by "Answer sent" for the older one', async () => {
    let now = feedOf({ asks: [oneAsk()] })
    await mount(
      asking(),
      place,
      answers(() => now),
    )
    await settle()
    // The answer's own re-read finds the agent already asking something else.
    now = feedOf({
      asks: [oneAsk({ question_id: 'q2', question: 'Which region should it run in?' })],
    })
    await click(el.querySelector('.iii-cloud-mini-choice'))
    await settle()
    const card = el.querySelector('.iii-cloud-mini-ask')?.textContent ?? ''
    expect(card).toContain('Which region should it run in?')
    expect(card).not.toContain('Answer sent')
  })

  it("with the composer off, the card's button takes the focus and Esc still minimizes", async () => {
    await mount(
      withAgent('waiting_for_you', { agent: { ...agent('waiting_for_you'), question_source: 'agent' } }),
      place,
      {
        ...answers(feedOf()),
        'iii-cloud::agent::feed': () => feedOf(),
      },
    )
    await settle()
    expect(box().disabled).toBe(true)
    await act(async () => void region()?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })))
    expect(region()).toBeNull()
    await click(pill())
    const focused = document.activeElement as HTMLElement
    expect(focused).not.toBe(document.body)
    expect(region()?.contains(focused)).toBe(true)
    await act(async () => void focused.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })))
    expect(region()).toBeNull()
  })

  it('on a phone, opening the pill does not focus the composer', async () => {
    ui.narrow = true
    ui.panes[keyOf] = { 'ho-1': false }
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    await click(pill())
    delete ui.panes[keyOf]
    ui.narrow = false
    expect(region()).toBeTruthy()
    expect(document.activeElement).not.toBe(box())
  })

  it('"Show all" appears only when the question is really cut', async () => {
    await mount(asking(), place, answers(feedOf({ asks: [oneAsk({ question: 'x '.repeat(150).trim() })] })))
    await settle()
    // jsdom measures nothing, so the text is not cut: no button, however long it is.
    expect(el.querySelector('.iii-cloud-mini-more')).toBeNull()
  })

  it('Esc minimizes to the pill, and the focus goes to the pill; opening the pill focuses the composer', async () => {
    await mount(withAgent('working'), place, answers(feedOf()))
    await settle()
    await act(async () => void box().dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })))
    expect(region()).toBeNull()
    expect(document.activeElement).toBe(pill())
    await click(pill())
    expect(document.activeElement).toBe(box())
  })
})

describe('one window per hand-off', () => {
  it("a second hand-off reads its own open state, not the first one's", async () => {
    // ho-2 was minimized on an earlier visit; ho-1 is open
    ui.panes['iii-cloud:mini:open'] = { 'ho-1': true, 'ho-2': false }
    let st = withAgent('working')
    const h = await mount(() => st, place, answers(feedOf()))
    await settle()
    expect(region()).toBeTruthy()
    st = { ...st, agent: { ...agent('working'), handoff_id: 'ho-2' } }
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await settle()
    delete ui.panes['iii-cloud:mini:open']
    expect(region()).toBeNull()
    expect(pillWords()).toContain('Working')
  })
})

describe('a new hand-off keeps the page under the window', () => {
  it('does not remount the page when the hand-off changes', async () => {
    let st = withAgent('working')
    const h = await mount(() => st, place, answers(feedOf()))
    await settle()
    const before = el.querySelector('.iii-cloud-main')
    expect(before).toBeTruthy()
    st = { ...st, agent: { ...agent('working'), handoff_id: 'ho-2' } }
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await settle()
    expect(el.querySelector('.iii-cloud-main')).toBe(before)
  })
})

describe("an agent whose chat can't be reached (stale state)", () => {
  it('says so with the last heard time, and stops saying it asks you', async () => {
    const s = withAgent('waiting_for_you', {
      agent: { ...agent('waiting_for_you'), question_source: 'agent', unreachable: true },
    })
    await mount(s, place, answers(feedOf({ asks: [oneAsk()] })))
    await settle()
    const text = region()?.textContent ?? ''
    expect(text).toContain("Can't reach your agent's chat · last heard")
    expect(text).not.toContain('Asks you')
    expect(el.querySelector('.iii-cloud-mini-ask')).toBeNull()
  })

  it('says it once, in relative time, with one way on: no second note, no second Open full chat', async () => {
    const s = withAgent('working', {
      agent: {
        ...agent('working'),
        unreachable: true,
        last_activity_at: new Date(Date.now() - 12 * 60_000).toISOString(),
      },
    })
    const h = fakeHost(s, answers(feedOf()))
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = vi.fn()
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    const text = region()?.textContent ?? ''
    expect(text).toContain("Can't reach your agent's chat · last heard 12 min ago.")
    expect(text).toContain('Open its chat to see if it still runs, or stop it.')
    expect(text).not.toContain("Can't read your agent's chat right now")
    expect(text.split('Open full chat').length - 1).toBe(1)
  })
})

describe("an agent in a harness that can't show chats", () => {
  it('gives one note and reads the feed no more', async () => {
    const s = withAgent('waiting_for_you', {
      agent: { ...agent('waiting_for_you'), question_source: 'agent', chat_unsupported: true },
    })
    const h = await mount(s, place, answers(feedOf()))
    await settle()
    const text = region()?.textContent ?? ''
    expect(text).toContain("This machine's harness can't show your agent's chat here. Update the harness worker.")
    expect(text).not.toContain("Can't reach")
    expect(feedCalls(h)).toEqual([])
  })
})

describe('a tapped choice', () => {
  it('says Sending… while the answer goes', async () => {
    let release!: () => void
    const ask = oneAsk()
    await mount(
      asking(),
      place,
      answers(feedOf({ asks: [ask] }), {
        'iii-cloud::agent::answer': () => new Promise((r) => (release = () => r({ session_id: 'sess-1' }))),
      }),
    )
    await settle()
    const choice = el.querySelector('.iii-cloud-mini-choice') as HTMLButtonElement
    await click(choice)
    expect(choice.textContent).toContain('Sending…')
    await act(async () => release())
  })
})
