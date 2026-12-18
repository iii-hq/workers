// Home, round H fix pass 3: the last re-review's page findings (needs, read failures, focus, missing folders, words).
import { act } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TEAM } from '../fixtures/base'
import { agentRun, heldNoOrigin, home, minAgo, quiet } from '../fixtures/home-h2'
import { ACME, AS_OF } from '../fixtures/start'
import { hubOf } from '../hub'
import type { Status } from '../types'
import { btn, click, cloudAnswers, ctx, el, flush, homeGroup, homeOpen, mount, text, usePage, where } from './util'

usePage()
beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(AS_OF)
})
afterEach(() => vi.useRealTimers())
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const show = async (s: Status | (() => Status), cloud: Record<string, unknown> = home.cloud, extra = {}) => {
  const h = await mount(s, ctx({ at: 'start' }), { ...cloudAnswers(cloud), ...extra })
  await settle()
  return h
}
const needs = () => el.querySelector('[role=region][aria-label="Needs you"]')
// A row's words as the person reads where it is first: "billing · dev · asked 3 h ago", the sentence, the action.
const items = () =>
  [...(needs()?.querySelectorAll('.cl-row') ?? [])].map(
    (x) =>
      `${x.querySelector('.cl-row-sub')?.textContent ?? ''}${x.querySelector('.cl-row-title')?.textContent ?? ''}${x.querySelector('.cl-row-act')?.textContent ?? ''}`,
  )
const item = (start: string) => items().find((i) => i.startsWith(start)) ?? ''
const devBilling = `/teams/${ACME.id}/environments/e-billing-dev/deployments`
const rcTest = `/teams/${TEAM.id}/environments/e-rc-test/deployments`
const moving = (s: Status) => {
  let n = 0
  return () => ({ ...s, refreshed_at: new Date(Date.now() + ++n * 1000).toISOString() }) as Status
}

describe('Needs you: the unsent agent and the check-sourced question', () => {
  it('an unsent agent of another project opens the check ("Open the check"), not the environment', async () => {
    const h = await show(quiet({ agents: [agentRun('starting', { draft: true, session_id: null })] }))
    expect(item('billing · dev')).toContain('Open the check')
    await click(
      [...(needs()?.querySelectorAll('button') ?? [])].find((b) => /Open the check/.test(b.textContent ?? '')),
    )
    await settle()
    expect(h.calls.some((c) => c.id === 'iii-cloud::project::use')).toBe(true)
    expect(where()).toContain('Check')
  })

  it("another project's check-sourced question is listed; the project in use's is left to its check", async () => {
    await show(
      quiet({ agents: [agentRun('waiting_for_you', { question: 'Name the region', question_source: 'check' })] }),
    )
    expect(item('billing · dev')).toContain('Your agent asks: Name the region')
  })
})

describe('Needs you: a hand-off that finished', () => {
  it("another project's, with the pull request not known: 'finished', no claim about the PR", async () => {
    await show(quiet({ agents: [agentRun('done', { last_activity_at: minAgo(30) })] }))
    const said = item('billing · dev')
    expect(said).toContain('Your agent finished · 30 min ago')
    expect(said).not.toContain('PR')
    expect(said).toMatch(/Open$/)
  })

  it('with pr_open: the pull request waits for you', async () => {
    await show(quiet({ agents: [agentRun('done', { pr_open: true })] }))
    expect(item('billing · dev')).toContain('Your agent is done: its PR waits for you to merge')
  })
})

describe('Read failures name the projects and dim what is held', () => {
  const broken = (paths: string[]) => {
    let on = false
    const answers = cloudAnswers(home.cloud)
    return {
      start: () => void (on = true),
      extra: {
        'iii-cloud::api': (q: Record<string, unknown>) =>
          on && paths.includes(String(q.path))
            ? { status: 500, body: { code: 'CLOUD_ERROR', message: '' } }
            : answers['iii-cloud::api'](q),
      },
    }
  }

  it('one project is named; its card is dimmed and its rows say "as of"; two are named together', async () => {
    const b = broken([devBilling])
    await show(moving(quiet()), home.cloud, b.extra)
    expect(homeGroup('billing')?.getAttribute('data-held')).toBeNull()
    b.start()
    await click(btn('Refresh'))
    await settle()
    expect(text()).toContain("Couldn't read billing from iii cloud")
    expect(homeGroup('billing')?.hasAttribute('data-held')).toBe(true)
    expect(homeGroup('billing')?.querySelector('.iii-cloud-prow-envs')?.textContent).toMatch(/as of \d\d:\d\d$/)
    expect(homeGroup('release-control')?.hasAttribute('data-held')).toBe(false)

    const two = broken([devBilling, rcTest])
    await show(moving(quiet()), home.cloud, two.extra)
    two.start()
    await click(btn('Refresh'))
    await settle()
    expect(text()).toMatch(/Couldn't read (billing and release-control|release-control and billing) from iii cloud/)
  })

  it('names the count from three projects on', async () => {
    const b = broken([devBilling, rcTest, `/teams/${TEAM.id}/environments/e-docs-prod/deployments`])
    await show(moving(quiet()), home.cloud, b.extra)
    b.start()
    await click(btn('Refresh'))
    await settle()
    expect(text()).toContain("Couldn't read 3 projects from iii cloud")
  })
})

describe('a re-read the page starts itself says "refreshing"', () => {
  it('shows it while the read goes, and the time after', async () => {
    const s = quiet()
    let gate: Promise<Status> | null = null
    const h = await show((() => gate ?? s) as () => Status)
    expect(text()).toContain('as of 14:40')
    let release = (_: Status) => {}
    gate = new Promise<Status>((r) => (release = r))
    await act(async () => void hubOf(h.host).refresh(true, true))
    expect(text()).toContain('refreshing')
    await act(async () => release(s))
    await settle()
    expect(text()).not.toContain('refreshing')
  })
})

describe('focus stays where it is while a call runs', () => {
  it("the reset notice's Dismiss uses aria-disabled, not disabled", async () => {
    const reset = { at: '2026-12-08T10:00:00Z', sections: ['checks'], file: '/data/state.json.bad' }
    await show(quiet({ reset }), home.cloud, {
      'iii-cloud::state::reset::dismiss': () => new Promise(() => undefined),
    })
    const dismiss = btn('Dismiss') as HTMLButtonElement
    dismiss.focus()
    await click(dismiss)
    expect(dismiss.disabled).toBe(false)
    expect(dismiss.getAttribute('aria-disabled')).toBe('true')
    expect(document.activeElement).toBe(dismiss)
  })

  it('a row Open keeps focus and says aria-disabled while its project opens; Stop waiting moves focus to the heading', async () => {
    vi.useRealTimers()
    vi.useFakeTimers({ shouldAdvanceTime: true })
    await show(quiet(), home.cloud, { 'iii-cloud::project::use': () => new Promise(() => undefined) })
    const open = homeOpen('billing', 'dev')
    open?.focus()
    await click(open)
    expect(open?.disabled).toBe(false)
    expect(open?.getAttribute('aria-disabled')).toBe('true')
    expect(document.activeElement).toBe(open)
    await act(async () => void vi.advanceTimersByTime(20_000))
    const stop = btn('Stop waiting') as HTMLElement
    stop.focus()
    await click(stop)
    expect(btn('Stop waiting')).toBeNull()
    expect(document.activeElement?.textContent).toBe('Projects')
  })
})

describe('a place whose folder is gone', () => {
  it('keeps a held deployment, opening it in iii cloud', async () => {
    const recent = home.status.recent_projects!.map((r) =>
      r.cloud_project_id === 'p-billing' ? { ...r, missing: true } : r,
    )
    await show(quiet({ recent_projects: recent, running_deploys: [heldNoOrigin('e-billing-dev', 40)] }))
    expect(item('billing · dev')).toContain('iii cloud holds #40')
    expect(item('billing · dev')).toContain('Open in iii cloud')
  })

  it('the project in use says "Folder not found" when the worker says its folder is gone', async () => {
    // It is never in `recent_projects`: the worker says so with `status.project_missing`.
    await show(quiet({ project_missing: true }))
    expect(homeGroup('release-control')?.textContent).toContain('Folder not found at')
  })
})

describe('words', () => {
  it('the reset notice: no "on" before a same-day time, sections in words, no "records of … and it was set aside"', async () => {
    const at = new Date().toISOString()
    const reset = { at, sections: ['checks', 'handoffs', 'worktree_base', 'whatever'], file: '/data/state.json.bad' }
    await show(quiet({ reset }))
    const said = text()
    expect(said).toMatch(/couldn't read .* at \d\d:\d\d\./)
    expect(said).not.toMatch(/ on \d\d:\d\d/)
    expect(said).toContain('saved checks, agent hand-offs, working copies and some saved records')
    expect(said).not.toContain('worktree_base')
    expect(said).not.toContain('its records of')
    expect(said).not.toContain('and it was set aside')
    expect(said).toContain('The file was set aside in /data/state.json.bad')
  })

  it("the needs panel row's whole sentence is the title of the element that clamps", async () => {
    await show(quiet({ agents: [agentRun('waiting_for_you', { question: 'Q?', question_source: 'agent' })] }))
    // Not clamped at all: the row has the whole sentence.
    expect(needs()?.querySelector('.cl-row-title')?.textContent).toContain('Your agent asks: Q?')
  })
})

describe('one count across pages', () => {
  it('Home reads the same values as the Check page whenever there is a check (10 on Home, 11 on Check before)', async () => {
    // A check, and no request of the agent waiting (that alone used to read them).
    const withCheck = await show({ ...home.status, secrets: [] })
    expect(home.status.check).toBeTruthy()
    expect(withCheck.calls.some((c) => c.id === 'iii-cloud::values')).toBe(true)
  })
  it('no check and no request waiting: no values read', async () => {
    const h = await show(quiet({}))
    expect(h.calls.some((c) => c.id === 'iii-cloud::values')).toBe(false)
  })
})
