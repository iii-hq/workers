// What waits in the Console's Needs you to go live, on this page: the same item, in its words, with its button (D-93, D-94).
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { agent, apiPath, base, failedDeploy, ready } from '../fixtures/base'
import { EVENTS_FN } from '../model'
import type { Deploy, Status } from '../types'
import { btn, click, cloudAnswers, ctx, el, flush, mount, text, usePage, windowOpen } from './util'

usePage()
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

const LIST = 'control-plane::attention::list'
const RESPOND = 'control-plane::attention::respond'
const ENV = base.project!.environment!.id
const item = (over: Record<string, unknown> = {}, of: Record<string, unknown> = {}) => ({
  id: 'control-plane:fix:1',
  title: 'Fix ready · 3 files',
  description: "Checked, but the cause wasn't found. Deploying it may not get production working again.",
  subject: { type: 'fix', value: JSON.stringify({ environment: ENV, about: 'inc-1', commit: ready.commit, ...of }) },
  actions: [
    { id: 'deploy', label: 'Deploy the fix', style: 'primary' },
    { id: 'dismiss', label: 'Dismiss' },
  ],
  created_at: 1,
  ...over,
})
/** Production, checked and passed, with a pull request this page does not know. */
const passed: Status = {
  ...base,
  check: { ...ready, plan: { ...ready.plan, confirmations: { resources: [], overrides: [] } } },
  checks: [],
  pr: null,
  agent: null,
  deploys: [],
}
const show = async (
  items: unknown[],
  at: Record<string, unknown>,
  status: Status | (() => Status) = passed,
  more = {},
) => {
  const h = await mount(status, ctx({ env: ENV, ...at }), { ...cloudAnswers({}), [LIST]: { items }, ...more })
  await settle()
  return h
}
const next = () => el.querySelector('section[aria-label=Next]')?.textContent ?? ''
const primaries = () => [...el.querySelectorAll('button[data-variant=primary]')].map((b) => b.textContent)
const answers = (h: { calls: { id: string; payload?: unknown }[] }) =>
  h.calls.filter((c) => c.id === RESPOND).map((c) => c.payload)

describe('a fix that waits in Needs you', () => {
  it('the check says what the item says, with its button: nothing about a pull request, or a lock', async () => {
    const h = await show([item()], { at: 'deploy' })
    expect(text()).toContain('Fix ready · 3 files')
    expect(text()).toContain("Checked, but the cause wasn't found. Deploying it may not get production working again.")
    expect(text()).not.toContain('No pull request yet')
    expect(text()).not.toContain('open it first')
    expect(text()).not.toContain('locked')
    expect(text()).toContain('Passed')
    expect(btn('Ask your agent to open the pull request')).toBeNull()
    expect(primaries()).toEqual(['Deploy the fix'])
    await click(btn('Deploy the fix'))
    await settle()
    expect(answers(h)).toEqual([{ item_id: 'control-plane:fix:1', action_id: 'deploy' }])
  })

  it('so does the Overview', async () => {
    await show([item()], { at: 'env' })
    expect(next()).toContain('Fix ready · 3 files')
    expect(next()).toContain("Checked, but the cause wasn't found.")
    expect([...el.querySelectorAll('section[aria-label=Next] button')].map((b) => b.textContent)).toEqual([
      'Deploy the fix',
    ])
  })

  it("the person's own commits are deployed, not fixed, by their name", async () => {
    const own = item({
      title: 'Ready to deploy · Ignore .venv/',
      description: 'Checked on this machine. Deploy it to put your commits live in production.',
      actions: [{ id: 'deploy', label: 'Deploy' }],
    })
    await show([own], { at: 'env' })
    expect(next()).toContain('Ready to deploy · Ignore .venv/')
    expect(btn('Deploy')).toBeTruthy()
    expect(text()).not.toContain('Deploy the fix')
  })

  it('of other commits than the check on screen: it is said above it, and the check keeps its own words', async () => {
    await show([item({}, { commit: 'e'.repeat(40) })], { at: 'deploy' })
    expect(text()).toContain('Fix ready · 3 files')
    expect(text()).toContain('No pull request yet')
    expect(btn('Deploy the fix')).toBeTruthy()
  })

  it('another environment, or another kind of item, is not this page', async () => {
    const other = { ...item(), id: 'x', subject: { type: 'function_id', value: 'shell::fs::rm' } }
    await show([item({}, { environment: 'elsewhere' }), other, { ...other, subject: null }], { at: 'deploy' })
    expect(text()).toContain('No pull request yet')
    expect(btn('Deploy the fix')).toBeNull()
  })

  it('refused: why, and what to do then is the button; nothing is unlocked', async () => {
    let now = item()
    const refused = item({
      description: 'main changed since the check. Ask the agent to check it again.',
      actions: [{ id: 'check_again', label: 'Ask to check it again' }],
    })
    const h = await show([], { at: 'deploy' }, passed, {
      [LIST]: () => ({ items: [now] }),
      [RESPOND]: () => {
        now = refused
        return { status: 'refused', message: refused.description, reason: 'main_moved' }
      },
    })
    await click(btn('Deploy the fix'))
    await settle()
    expect(text()).toContain('main changed since the check.')
    expect(text()).toContain('locked')
    expect(primaries()).toEqual(['Ask to check it again'])
    await click(btn('Ask to check it again'))
    await settle()
    expect(answers(h).at(-1)).toEqual({ item_id: 'control-plane:fix:1', action_id: 'check_again' })
  })

  it('from the press to the deployment it is on its way, and nothing offers it again (D-169)', async () => {
    let items = [item()]
    let answered = (_: unknown) => {}
    let now = passed
    const h = await show([], { at: 'env' }, () => now, {
      [LIST]: () => ({ items }),
      [RESPOND]: () => new Promise((r) => (answered = r)),
    })
    const tell = (fn: string | undefined, event: unknown) =>
      act(async () => {
        h.handlers.get(fn ?? '')?.(event)
        for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0))
      })
    const change = (event: Record<string, unknown>) =>
      tell(`${EVENTS_FN}::console-test`, { terminal: false, summary: '', id: ENV, ...event })
    const going = () => {
      expect(next()).toContain('Deploying…')
      expect(next()).not.toContain('passed the check')
      expect(btn('Review and deploy')).toBeNull()
      expect(btn('Deploy the fix')).toBeNull()
    }
    await click(btn('Deploy the fix'))
    going()
    // The press closes the item before anything is sent.
    items = []
    await tell(
      [...h.handlers.keys()].find((k) => k.startsWith(`${EVENTS_FN}-fix-`)),
      {},
    )
    going()
    await change({ kind: 'sending', record: { environment_id: ENV, commit: ready.commit } })
    // The control plane doesn't wait for the whole sending.
    now = { ...passed, sending: ready.commit }
    answered({ status: 'completed' })
    await settle()
    going()
    const d = { ...failedDeploy, id: 'dep-9', number: 9, environment_id: ENV, check_id: ready.id, error: null }
    const running = { ...d, failure: null, outcome: 'running', status: 'building', finished_at: null }
    now = { ...passed, deploys: [running as unknown as Deploy] }
    await change({ kind: 'deploy', id: 'dep-9', record: running })
    await change({ kind: 'sending', record: { environment_id: ENV, commit: null } })
    expect(next()).toContain('Deploying ')
    expect(btn('Follow')).toBeTruthy()
    expect(btn('Review and deploy')).toBeNull()
  })

  describe('from the press until it is live, the panel says it is the person’s (D-318)', () => {
    const mine = { sha: ready.commit, message: 'Count the opening hours' }
    /** What GitHub made of it, and iii cloud lists as a push before this worker says it is its own. */
    const merge = { sha: '25b2303'.padEnd(40, '0'), message: `${mine.message} (#4)` }
    const p = passed.project!
    const at = (checkout: Partial<typeof p.checkout>, over: Partial<Status> = {}): Status => ({
      ...passed,
      check: { ...passed.check!, commits: [mine], went_up: !!over.deploys?.[0]?.check_id },
      project: {
        ...p,
        environment: { ...p.environment!, production: true },
        checkout: { ...p.checkout, changed_files: [], not_served: [mine], unsent: [mine], ...checkout },
      },
      ...over,
    })
    const deploy = (over: Record<string, unknown>) =>
      ({
        ...failedDeploy,
        ...{ id: 'dep-7', number: 7, environment_id: ENV, type: 'push', commit: merge, pr: null, check_id: null },
        ...{ from_console: false, approved_by_worker: false, checked_ready: false, error: null, failure: null },
        ...{ outcome: 'running', status: 'building', finished_at: null },
        ...over,
      }) as unknown as Deploy
    const linked = { check_id: ready.id, pr: 4, checked_ready: true }
    const watch = async (first: Status) => {
      let now = first
      const list = { [apiPath('/deployments', ENV)]: { deployments: [], next_cursor: null } }
      const h = await show([], { at: 'env' }, () => now, { ...cloudAnswers(list), [LIST]: { items: [] } })
      const event = (kind: string, id: string, record: unknown) =>
        act(async () => {
          h.handlers.get(`${EVENTS_FN}::console-test`)?.({ kind, id, record, terminal: false, summary: '' })
          for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0))
        })
      return {
        /** The worker says so, and any read of its status from now on says `status`. */
        sends: (commit: string | null, status: Status) => {
          now = status
          return event('sending', ENV, { environment_id: ENV, commit })
        },
        deploys: (d: Deploy, status: Status) => {
          now = status
          return event('deploy', d.id, d)
        },
      }
    }
    const buttons = () => [...el.querySelectorAll('section[aria-label=Next] button')].map((b) => b.textContent)

    it('its merge is no unchecked push, and what the folder still lacks is said to be live', async () => {
      const page = await watch(at({}))
      const sending = () => {
        expect(next()).toContain('Deploying…')
        expect(next()).toContain(`Sending ${mine.sha.slice(0, 7)} to `)
        expect(buttons()).toEqual([])
      }
      await page.sends(mine.sha, at({}, { sending: mine.sha }))
      sending()
      const listed = deploy({})
      await page.deploys(listed, at({}, { sending: mine.sha, deploys: [listed] }))
      sending()
      // A read that knows neither of the press nor whose the deployment is.
      await page.sends(null, at({}, { deploys: [listed] }))
      sending()
      const own = deploy(linked)
      await page.deploys(own, at({}, { deploys: [own] }))
      expect(next()).toContain('Deploying 25b2303 to ')
      expect(next()).toContain('Checked here and passed. Nothing to do: you can leave this screen')
      const live = deploy({ ...linked, outcome: 'ready', status: 'ready', finished_at: new Date().toISOString() })
      await page.deploys(live, at({}, { deploys: [live] }))
      expect(next()).toContain('Your commit is live in #7')
      expect(next()).not.toContain('Publish with your agent')
      // The folder is read again: the same words.
      const said = next()
      await page.sends(null, at({ not_served: [], unsent: [], live_as_another: [mine] }, { deploys: [live] }))
      expect(next()).toBe(said)
    })

    it('while there is nothing to do, it only offers to follow it', async () => {
      await watch(at({}, { deploys: [deploy(linked)] }))
      expect(next()).toContain('Nothing to do: you can leave this screen')
      expect(buttons()).toEqual(['Follow'])
    })

    it('a commit made since is what goes next, alone', async () => {
      const live = deploy({ ...linked, outcome: 'ready', status: 'ready', finished_at: new Date().toISOString() })
      const newer = { sha: 'd'.repeat(40), message: 'Say the holidays' }
      await watch(at({ not_served: [newer, mine], unsent: [newer, mine] }, { deploys: [live] }))
      expect(next()).toContain('1 commit on ')
      expect(next()).toContain('Say the holidays')
    })

    it('a push nobody pressed here is said as it is, and a failed deploy put nothing live', async () => {
      const listed = deploy({})
      const page = await watch(at({}, { deploys: [listed] }))
      expect(next()).toContain("branch, and it's deploying without a check")
      expect(buttons()).toContain('Watch deployment #7')
      const failed = deploy({ ...linked, outcome: 'canceled', status: 'canceled' })
      await page.deploys(failed, at({}, { deploys: [failed] }))
      expect(next()).not.toContain('is live')
    })
  })

  it('pressed elsewhere, the check says it is on its way, and offers nothing meanwhile (D-169)', async () => {
    let items = [item()]
    let now = passed
    const h = await show([], { at: 'deploy' }, () => now, { [LIST]: () => ({ items }) })
    const change = (commit: string | null) =>
      act(async () => {
        now = { ...passed, sending: commit }
        h.handlers.get(`${EVENTS_FN}::console-test`)?.({
          kind: 'sending',
          id: ENV,
          terminal: !commit,
          summary: '',
          record: { environment_id: ENV, commit },
        })
        items = []
        h.handlers.get([...h.handlers.keys()].find((k) => k.startsWith(`${EVENTS_FN}-fix-`)) ?? '')?.({})
        for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0))
      })
    await change(ready.commit)
    expect((btn('Deploying…') as HTMLButtonElement).disabled).toBe(true)
    expect(text()).not.toContain('No pull request yet')
    expect(btn('Ask your agent to open the pull request')).toBeNull()
    // It was refused, and nothing waits for the person any more: the check has its own words again.
    await change(null)
    expect(btn('Deploying…')).toBeNull()
  })

  it('once it went, the check says so, and offers no pull request', async () => {
    const went = {
      ...failedDeploy,
      id: 'dep-9',
      number: 9,
      environment_id: ENV,
      check_id: ready.id,
      pr: null,
      error: null,
      failure: null,
    }
    for (const [outcome, said] of [
      ['running', 'Unlocks when deployment #9 is done.'],
      ['ready', 'went out as #9: nothing new to deploy.'],
    ] as const) {
      await show(
        [],
        { at: 'deploy' },
        { ...passed, deploys: [{ ...went, outcome, status: outcome } as unknown as Deploy] },
      )
      expect(text()).toContain(said)
      expect(text()).not.toContain('No pull request yet')
      expect(btn('Ask your agent to open the pull request')).toBeNull()
      expect((btn('Deploy to production') as HTMLButtonElement).disabled).toBe(true)
    }
  })

  it('it is read again when Needs you changes', async () => {
    let items = [item()]
    const h = await show([], { at: 'deploy' }, passed, { [LIST]: () => ({ items }) })
    expect(btn('Deploy the fix')).toBeTruthy()
    const [fn] = [...h.handlers.keys()].filter((k) => k.startsWith(`${EVENTS_FN}-fix-`))
    expect(h.observed).toContainEqual({ source: 'control-plane::on-attention-required', target: fn })
    items = []
    await act(async () => h.handlers.get(fn)?.({}))
    await settle()
    expect(btn('Deploy the fix')).toBeNull()
  })

  it("a finished agent's window leads to the same button, not to the check", async () => {
    windowOpen('ho-1')
    const done = {
      ...agent('done'),
      handoff_id: 'ho-1',
      kind: 'live_fix' as const,
      last_activity_at: new Date().toISOString(),
    }
    await show([item()], { at: 'env' }, { ...passed, agent: done })
    expect(btn('Open the check')).toBeNull()
    expect(btn('Merge and deploy on the Check')).toBeNull()
    expect(btn('Deploy the fix')).toBeTruthy()
  })

  it('what "Do it for me" has ready is reviewed here: the page keeps its own button (D-197)', async () => {
    const open = { page_id: 'iii-cloud', context: { at: 'deploy', env: ENV } }
    const review = item({
      title: 'Ready to deploy · 1 file',
      actions: [{ id: 'review', label: 'Review and deploy', open }],
    })
    await show([review], { at: 'deploy' })
    expect(btn('Review and deploy')).toBeNull()
    expect(text()).toContain('No pull request yet')
  })

  it('one chat takes many fixes: on the page of another one, its button says which fix it deploys (D-200)', async () => {
    windowOpen('ho-1')
    const done = { ...agent('done'), handoff_id: 'ho-1', kind: 'deploy_fix' as const }
    const commit = item({}, { about: 'd-16' })
    const row = {
      handoff_id: 'ho-1',
      session_id: 'sess-1',
      environment_id: ENV,
      deployment_id: 'd-16',
      deployment_number: 16,
      incident_id: null,
      state: 'ready',
      why: null,
      files: 3,
      commit: ready.commit,
    }
    const other = { ...failedDeploy, id: 'd-13', number: 13, environment_id: ENV }
    const status = { ...passed, agent: { ...done, last_activity_at: new Date().toISOString() }, deploys: [other] }
    await show([commit], { at: 'env', tab: 'deploys', deployment: 'd-13' }, status, {
      'iii-cloud::project::status': { fixes: [row] },
    })
    const window = el.querySelector('.iii-cloud-mini')
    expect(window?.textContent).toContain('Fix #16 ready · 3 files')
    expect(window?.textContent).not.toContain('check it again')
  })

  it('without the control plane the page is as it was', async () => {
    const none = Object.assign(new Error('function not found'), { code: 'function_not_found' })
    await show([], { at: 'deploy' }, passed, { [LIST]: none })
    expect(text()).toContain('No pull request yet')
  })
})
