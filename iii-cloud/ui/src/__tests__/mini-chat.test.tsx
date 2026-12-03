// The mini chat: one small window on every project place. No agent: a pill and a composer that starts one; at
// work: its steps, its last lines and the composer; asking: the question with its choices; done: what it made and
// the next action. It hides while the full chat is open beside the page.

import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { CloudPage } from '../CloudPage'
import { agent, base, pr, ready } from '../fixtures/base'
import type { AgentFeed, Status } from '../types'
import { ui } from './hooks-mock'
import { fakeHost } from './host'
import { btn, click, cloudAnswers, ctx, el, flush, mount, root, usePage } from './util'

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
    expect(made?.payload).toMatchObject({ kind: 'ready' })
    expect(String(made?.payload?.text)).toContain('Fix the compose file and tell me what you changed')
    // The page sends it itself: the person already wrote it.
    expect(made?.payload).not.toHaveProperty('draft')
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

describe('the full chat', () => {
  it('opens beside the page, and the mini chat hides until the person is back on the page', async () => {
    const openScreen = vi.fn()
    const h = fakeHost(withAgent('working'), answers(feedOf()))
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    await act(async () => root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...place} />))
    await settle()
    await click(btn('Open full chat'))
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:sess-1', relativeTo: 'ext:iii-cloud', reuseBeside: true })
    expect(region()).toBeNull()
    expect(pill()).toBeNull()
    await act(
      async () => void el.querySelector('.iii-cloud-shell')?.dispatchEvent(new Event('pointerdown', { bubbles: true })),
    )
    expect(region()).toBeTruthy()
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
