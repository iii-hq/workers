// The fixes that wait for the agent of the environment (D-120, D-121): who asks, in which turn each is, and the way out.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { type FixStatus, fixName, lineOf, namedFix, turnWord } from '../fixLine'
import { agent, base, failedDeploy } from '../fixtures/base'
import { hubOf } from '../hub'
import type { Deploy, Status } from '../types'
import { unfit } from './schema'
import { btn, click, cloudAnswers, ctx, el, flush, mount, usePage } from './util'

usePage()
const READ = 'iii-cloud::project::status'
const ENV = base.project!.environment!.id
const deploy = (number: number, over: Partial<Deploy> = {}): Deploy => ({
  ...failedDeploy,
  id: `dep-${number}`,
  number,
  environment_id: ENV,
  created_at: new Date().toISOString(),
  finished_at: new Date().toISOString(),
  ...over,
})
const deploys = [deploy(43), deploy(42), deploy(41)]
const fix = (n: number, over: Partial<FixStatus> = {}): FixStatus => ({
  handoff_id: `h${n}`,
  session_id: 's1',
  environment_id: ENV,
  deployment_id: `dep-${n}`,
  state: 'starting',
  why: null,
  files: 0,
  ...over,
})
/** The worker's whole answer with `fixes` in it, as its schema has it. */
const says = (fixes: FixStatus[]) => {
  const answer = { account: 'connected', read_at: null, iii_version: null, folders: [], fixes }
  expect(unfit(READ, 'response_schema', answer)).toEqual([])
  return answer
}
const behind = (id: string, position: number, asks = false) => ({ waits_for: { handoff_id: id, position, asks } })
const of = (fixes: FixStatus[], s: Partial<Status> = {}) => lineOf(fixes, { ...base, deploys, ...s }, ENV, Date.now())

describe('the line of fixes', () => {
  it('has the one in front, and each of the others in its turn', () => {
    const line = of([fix(43, behind('h41', 2)), fix(41, { state: 'working' }), fix(42, behind('h41', 1))])
    expect(line.front).toMatchObject({ number: 41, at: 'Working', asks: false, chat: 's1' })
    expect(line.waiting.map((f) => [f.number, turnWord(f.position)])).toEqual([
      [42, 'Next in line'],
      [43, '2nd in line'],
    ])
  })

  it('one about the errors of a worker is named by it', () => {
    const [f] = of([fix(41), fix(9, { deployment_id: null, worker: 'api', ...behind('h41', 1) })]).waiting
    expect(fixName(f)).toBe('Fix for api')
  })

  it('a check in front has no number, and its chat is the one of the agent on the page', () => {
    const line = of([fix(42, behind('ho-1', 1, true))], { agent: agent('waiting_for_you') })
    expect(line.front).toMatchObject({ number: null, at: 'Asks you', asks: true, chat: 'sess-1' })
  })

  it('one in front that could not start says why, and one whose turn came is no longer in line', () => {
    const line = of([fix(41, { state: 'failed', why: 'no_default_model' }), fix(42, behind('h41', 1))])
    expect(line.front?.at).toBe("Can't start: no model is set up")
    expect(of([fix(41, { state: 'failed', why: 'not_connected' }), fix(42, behind('h41', 1))]).front?.at).toContain(
      'signed out',
    )
    expect(of([fix(42)])).toMatchObject({ front: null, waiting: [], left: [] })
  })

  it('the one that has just ended has one row, while the next one is about to begin (D-207)', () => {
    const now = (fixes: FixStatus[]) => lineOf(fixes, { ...base, deploys }, ENV, Date.now(), 'aaa1111')
    const h41 = fix(41, { state: 'ready', commit: 'aaa1111', files: 5 })
    const line = now([h41, fix(42, behind('h41', 1))])
    expect(line.ready).toMatchObject({ number: 41, files: 5 })
    expect(line.front).toBeNull()
    expect(line.waiting).toMatchObject([{ number: 42, position: 1 }])
    // It ended with nothing of its own to do: #41 fixes it.
    const h42 = fix(42, { state: 'failed', why: 'already_fixed', fixed_by: { handoff_id: 'h41', about: '#41' } })
    const over = now([h41, h42, fix(43, behind('h42', 1))])
    expect(over.carried).toMatchObject([{ number: 42, none: true }])
    expect([over.front, over.waiting.length]).toEqual([null, 1])
  })

  it('says a turn as people do', () => {
    expect([1, 2, 3, 4, 11, 12, 21, 22].map((n) => turnWord(n).split(' ')[0])).toEqual([
      'Next',
      '2nd',
      '3rd',
      '4th',
      '11th',
      '12th',
      '21st',
      '22nd',
    ])
  })

  it('one that left by itself is said for a day, with what serves since; one the person took out is not', () => {
    const live = [deploy(44, { outcome: 'ready', status: 'ready' }), ...deploys]
    const gone = fix(42, { state: 'stopped', why: 'already_fixed' })
    expect(of([gone], { deploys: live }).left).toMatchObject([{ number: 42, live: 44 }])
    // One that only asked ends so too (D-175).
    expect(of([{ ...gone, why: 'live_again' }], { deploys: live }).left).toMatchObject([{ number: 42, live: 44 }])
    expect(of([fix(42, { state: 'stopped' })], { deploys: live }).left).toEqual([])
    const old = new Date(Date.now() - 2 * 86_400_000).toISOString()
    expect(of([gone], { deploys: [deploy(42, { created_at: old, finished_at: old })] }).left).toEqual([])
  })

  const h1 = (over: Partial<FixStatus> = {}) => fix(41, { state: 'ready', files: 2, commit: 'aaa1111', ...over })
  const with_ = (fixes: FixStatus[], commit: string | null) =>
    lineOf(fixes, { ...base, deploys }, ENV, Date.now(), commit)
  const waits = { id: 'i', title: 'Fix ready · 2 files', detail: 'Checked on this machine.', commit: 'aaa1111' }

  it('one that is ready is said beside the next one, at work, asking or failed, while Needs you has it', () => {
    const at = (state: FixStatus['state'], why: string | null = null) =>
      with_([h1(), fix(42, { state, why })], 'aaa1111')
    expect(at('working').ready).toMatchObject({ number: 41, files: 2, also: '' })
    expect(at('working').front?.at).toBe('Working, on top of Fix #41')
    expect(at('asking').front).toMatchObject({ number: 42, at: 'Asks you', asks: true })
    expect(at('failed', 'gave_up').front).toMatchObject({ failed: true, at: "Couldn't fix it" })
    expect(at('stopped').front).toBeNull()
    // The worker keeps `ready` of one that went live: Needs you is who knows.
    expect(with_([h1(), fix(42, { state: 'working' })], null)).toMatchObject({ ready: null, front: null })
    // A number this page doesn't know comes from the worker.
    expect(with_([h1({ deployment_id: 'x', deployment_number: 12 })], 'aaa1111').ready?.number).toBe(12)
  })

  it('two that go live together are said before the press', () => {
    const gone = (n: number, by: string) => fix(n, { state: 'stopped', why: 'replaced', goes_with: by })
    const both = with_([gone(41, 'h42'), h1({ ...fix(42), state: 'ready', files: 3, carries: ['h41'] })], 'aaa1111')
    expect(both.ready).toMatchObject({ number: 42, also: 'Fix #41' })
    expect(both.carried.map((f) => f.number)).toEqual([41])
    const said = namedFix({ ...waits, next: null, deploys: true, going: false }, both)
    expect(said?.title).toBe('Fix #42 ready · 2 files')
    expect(said?.detail).toMatch(/^With Fix #41\. /)
    const three = with_(
      [gone(41, 'h43'), gone(42, 'h43'), h1({ ...fix(43), state: 'ready', carries: ['h41', 'h42'] })],
      'aaa1111',
    )
    expect(namedFix({ ...waits, next: null, deploys: true, going: false }, three)?.detail).toMatch(/^With 2 more\. /)
  })

  /** Production's failed deployment `n`, with what Needs you has. */
  const page = async (n: number, fixes: () => FixStatus[], a: Status['agent']) => {
    const item = {
      id: 'item-1',
      title: 'Fix ready · 2 files',
      description: 'Checked on this machine.',
      subject: { type: 'fix', value: JSON.stringify({ environment: ENV, commit: 'aaa1111' }) },
      // The button is the item's, which says how many go live.
      actions: [{ id: 'deploy', label: fixes().some((f) => f.carries) ? 'Deploy both fixes' : 'Deploy the fix' }],
      created_at: 1,
    }
    const status = { ...base, deploys, check: null, checks: [], pr: null, agent: a } as Status
    const h = await mount(status, ctx({ at: 'deploy', env: ENV, deploy: `dep-${n}` }), {
      ...cloudAnswers({}),
      [READ]: () => says(fixes()),
      'control-plane::attention::list': () => ({ items: [item] }),
      'control-plane::attention::respond': () => ({ status: 'completed' }),
    })
    for (let i = 0; i < 5; i++) await flush()
    return { h, line: () => el.querySelector('section[aria-label="Fixes in line"]') }
  }
  const at42 = { ...agent('working'), handoff_id: 'h42', kind: 'deploy_fix' } as Status['agent']

  it("on the page of the next one, what is ready has its own button, and it isn't this page's action", async () => {
    let fixes = [h1(), fix(42, { state: 'working' })]
    const { h, line } = await page(42, () => fixes, at42)
    expect(line()?.textContent).toContain('Fix #41Ready · 2 filesDeploy the fix')
    expect(line()?.textContent).toContain('Fix #42Working, on top of Fix #41')
    expect([...el.querySelectorAll('button')].filter((b) => b.textContent === 'Deploy the fix')).toHaveLength(1)
    await click(btn('Deploy the fix'))
    expect(h.calls.find((c) => c.id === 'control-plane::attention::respond')?.payload).toEqual({
      item_id: 'item-1',
      action_id: 'deploy',
    })
    // The worker says that the line changed: it is read again, with no timer.
    fixes = [h1(), fix(42, { state: 'working' }), fix(43, behind('h42', 1))]
    await act(async () => {
      const line = h.observed.find((o) => o.target.includes('-line-'))
      expect(line?.source).toMatchObject({ filters: { 'input.kind': { $in: ['queue', 'agent'] } } })
      h.handlers.get(line?.target ?? '')?.({ kind: 'queue', id: ENV })
      await flush()
    })
    expect(line()?.textContent).toContain('Fix #43Next in line')
  })

  it('what an older worker lacks is not said, and any other refusal is, with the way to read it again', async () => {
    let answer: () => unknown = () => {
      throw { code: 'invalid_request', message: 'missing field `folders`' }
    }
    const status = { ...base, deploys, check: null, checks: [], pr: null, agent: at42 } as Status
    const h = await mount(status, ctx({ at: 'deploy', env: ENV, deploy: 'dep-42' }), {
      ...cloudAnswers({}),
      [READ]: () => answer(),
    })
    for (let i = 0; i < 5; i++) await flush()
    const sorry = "Couldn't read the fixes in line"
    expect(el.textContent).toContain(sorry)
    answer = () => says([fix(42, { state: 'working' }), fix(43, behind('h42', 1))])
    await click(btn('Try again'))
    expect(el.textContent).not.toContain(sorry)
    expect(el.querySelector('section[aria-label="Fixes in line"]')?.textContent).toContain('Fix #43Next in line')
    answer = () => {
      throw { code: 'function_not_found', message: 'Function iii-cloud::project::status not found' }
    }
    const line = h.observed.find((o) => o.target.includes('-line-'))
    await act(async () => {
      h.handlers.get(line?.target ?? '')?.({ kind: 'queue', id: ENV })
      await flush()
    })
    expect(el.textContent).not.toContain(sorry)
  })

  it('on the page of one that goes with another, the way there is the one button', async () => {
    const both = [
      fix(41, { state: 'stopped', why: 'replaced', goes_with: 'h42' }),
      h1({ ...fix(42), state: 'ready', files: 3, carries: ['h41'], commit: 'aaa1111' }),
    ]
    const { line } = await page(41, () => both, null)
    expect(line()?.textContent).toContain('Fix #42Ready, with Fix #41 · 3 files')
    expect(line()?.textContent).toContain('Fix #41Goes with Fix #42')
    expect(btn('Deploy both fixes')).toBeFalsy()
    expect(btn('Fix with your agent')).toBeFalsy()
    await click(btn('Open #42'))
    for (let i = 0; i < 5; i++) await flush()
    expect(btn('Deploy both fixes')).toBeTruthy()
  })

  /** The environment's page, or its deployments, while `ready` waits and #43 is the newest failure. */
  const place = async (at: 'env' | 'deployments', first: FixStatus[], a: Status['agent'] = null, about = 'dep-41') => {
    let fixes = first
    const item = {
      id: 'item-1',
      title: 'Fix ready · 2 files',
      description: 'Checked on this machine.',
      subject: { type: 'fix', value: JSON.stringify({ environment: ENV, commit: 'aaa1111', about }) },
      actions: [{ id: 'deploy', label: 'Deploy the fix' }],
      created_at: 1,
    }
    const brief = a && { ...base.handoff_brief, kind: 'deploy_fix', deploy: { id: 'dep-41' } }
    const status = { ...base, deploys, check: null, checks: [], pr: null, agent: a, handoff_brief: brief } as Status
    const h = await mount(status, ctx({ at, env: ENV }), {
      ...cloudAnswers({}),
      [READ]: () => (fixes.length ? says(fixes) : Promise.reject({ code: 'function_not_found', message: 'none' })),
      'control-plane::attention::list': () => ({
        items: fixes.some((f) => f.state === 'ready') || !fixes.length ? [item] : [],
      }),
    })
    for (let i = 0; i < 5; i++) await flush()
    const part = (label: string) => el.querySelector(`section[aria-label="${label}"]`)
    const buttons = (of: Element | null | undefined) =>
      [...(of?.querySelectorAll('button') ?? [])].map((b) => b.textContent)
    /** The worker tells that the line changed. */
    const moves = (next: FixStatus[]) =>
      act(async () => {
        fixes = next
        h.handlers.get(h.observed.find((o) => o.target.includes('-line-'))?.target ?? '')?.({ kind: 'queue', id: ENV })
        await flush()
      })
    return { part, buttons, moves }
  }

  it('a failure with no fix of its own has its button, with the ready one of another beside it (D-158)', async () => {
    const list = await place('deployments', [h1()])
    const card = el.querySelector('.iii-cloud-dnotice')
    expect(card?.textContent).toContain('#43 failed at')
    expect(list.buttons(card)[0]).toBe('Fix with your agent')
    expect(card?.textContent).not.toContain('Deploy the fix')
    expect(list.part('Fixes in line')?.textContent).toContain('Fix #41Ready · 2 filesDeploy the fix')
  })

  it('so on the Overview, under the fix that is ready (D-158)', async () => {
    const home = await place('env', [h1()])
    expect(home.part('Next')?.textContent).toContain('Fix #41 ready · 2 files')
    expect(home.buttons(home.part('Next'))).toEqual(['Deploy the fix'])
    expect(home.part('Also')?.textContent).toContain('#43 failed at')
    expect(home.buttons(home.part('Also'))[0]).toBe('Fix with your agent')
  })

  it('with the line not read, what waits in Needs you says what it fixes (D-158)', async () => {
    const unread = await place('deployments', [])
    expect(unread.buttons(el.querySelector('.iii-cloud-dnotice'))[0]).toBe('Fix with your agent')
  })

  it('the newest failure is offered beside the agent at work on another, until it has its turn (D-158)', async () => {
    const busy = { ...agent('working'), handoff_id: 'h41', kind: 'deploy_fix' } as Status['agent']
    const { part, buttons, moves } = await place('env', [fix(41, { state: 'working' })], busy)
    expect(buttons(part('Also'))[0]).toBe('Fix with your agent')
    await moves([fix(41, { state: 'working' }), fix(43, behind('h41', 1))])
    expect(part('Also')).toBeNull()
  })

  it('its own ready fix is the next step, once (D-158)', async () => {
    const { part, buttons } = await place('env', [h1({ deployment_id: 'dep-43', handoff_id: 'h43' })], null, 'dep-43')
    expect(buttons(part('Next'))).toEqual(['Deploy the fix'])
    expect(part('Also')).toBeNull()
  })

  it('one that the ready fix has already says so, with the way there, and nothing failed (D-161)', async () => {
    const same = fix(42, {
      state: 'failed',
      why: 'already_fixed',
      fixed_by: { handoff_id: 'h41', about: 'dep-41' },
    })
    const { line } = await page(42, () => [h1(), same], null)
    expect(line()?.textContent).toContain('Fix #41Ready · 2 files')
    expect(line()?.textContent).toContain('Fix #42Fix #41 already fixes it')
    expect(line()?.querySelector('[data-look=failed]')).toBeNull()
    expect(el.textContent).not.toContain("Couldn't fix it")
    expect(btn('Fix with your agent')).toBeFalsy()
    await click(btn('Open #41'))
    for (let i = 0; i < 5; i++) await flush()
    expect(btn('Deploy the fix')).toBeTruthy()

    // The next one waits for its turn behind another agent: this one is not who works.
    const third = [h1(), same, fix(43, { state: 'working' })]
    expect(with_(third, 'aaa1111').front).toMatchObject({ number: 43, failed: false })
  })

  it('two that went live together, and one that left the line, are over: nothing is offered for them (D-130)', async () => {
    const at = new Date().toISOString()
    const live = (fixes?: string[]) => deploy(44, { outcome: 'ready', status: 'ready', finished_at: at, fixes })
    // The worker keeps `ready` in its list after the deploy: Needs you has nothing of it.
    const both = [
      fix(41, { state: 'stopped', why: 'replaced', goes_with: 'h42' }),
      h1({ ...fix(42), state: 'ready', carries: ['h41'], commit: 'aaa1111' }),
    ]
    const over = async (n: number, fixes: FixStatus[], up: Deploy) => {
      const status = { ...base, deploys: [up, ...deploys], check: null, checks: [], pr: null, agent: null } as Status
      await mount(status, ctx({ at: 'deploy', env: ENV, deploy: `dep-${n}` }), {
        ...cloudAnswers({}),
        [READ]: () => says(fixes),
        'control-plane::attention::list': () => ({ items: [] }),
      })
      for (let i = 0; i < 5; i++) await flush()
      for (const label of ['Fix with your agent', 'Open the check', 'Deploy both fixes', 'Open #42'])
        expect(btn(label), `#${n} ${label}`).toBeFalsy()
      return el.querySelector('section[aria-label="Fixes in line"]')?.textContent
    }
    for (const n of [41, 42]) {
      expect(await over(n, both, live(['dep-41', 'dep-42']))).toBeUndefined()
      expect(el.textContent).toContain('Fixed by #44. Live since')
    }
    const left = [fix(42, { state: 'stopped', why: 'already_fixed' })]
    expect(await over(42, left, live())).toContain('Fix #42 left the line')
    expect(el.textContent).toContain('Live again since #44.')
  })

  it('a message the person never sent holds the line, and its button leads there', async () => {
    const draft = { waits_for: { handoff_id: 'h0', position: 1, asks: false, draft: true } }
    const unsent = { ...agent('starting'), handoff_id: 'h0', draft: true, session_id: null } as Status['agent']
    const { line } = await page(42, () => [fix(42, draft)], unsent)
    expect(line()?.textContent).toContain('Your unsent messageThe line waits for itOpen chat')
    expect(line()?.querySelector('[role=status]')?.textContent).toBe('Fix #42 waits for your unsent message.')
  })

  it('on the page: the question of the one in front is one press away, and a fix is taken out by its own button', async () => {
    let fixes = [fix(41, { state: 'asking' }), fix(42, behind('h41', 1, true)), fix(43, behind('h41', 2, true))]
    const status = {
      ...base,
      deploys,
      check: null,
      agent: { ...agent('waiting_for_you'), handoff_id: 'h41' },
    } as Status
    const h = await mount(status, ctx({ at: 'env', env: ENV }), {
      ...cloudAnswers({}),
      [READ]: () => says(fixes),
      'iii-cloud::handoff::stop': () => {
        fixes = fixes.filter((f) => f.handoff_id !== 'h43')
        return {}
      },
    })
    const openConversation = vi.fn()
    Object.assign(h.host.chat as object, { openConversation })
    for (let i = 0; i < 5; i++) await flush()
    const line = () => el.querySelector('section[aria-label="Fixes in line"]')
    expect(line()?.textContent).toContain('Fix #41Asks you')
    // Its buttons share a box that wraps with the words: in a narrow column they go under them, never over (R9).
    for (const b of line()?.querySelectorAll('button') ?? [])
      expect(b.closest('.iii-cloud-line-main')?.querySelector('.iii-cloud-line-text'), b.textContent ?? '').toBeTruthy()
    const { process } = globalThis as unknown as {
      process: { cwd(): string; getBuiltinModule(n: string): { readFileSync(p: string, e: string): string } }
    }
    const css = process.getBuiltinModule('node:fs').readFileSync(`${process.cwd()}/src/css/check.css`, 'utf8')
    expect(css).toMatch(/\.iii-cloud-line-main \{[^}]*flex-wrap: wrap;/)
    expect(css).toMatch(/\.iii-cloud-line-text \{[^}]*flex: 1 1 140px;/)
    expect(line()?.querySelector('[role=status]')?.textContent).toBe('2 fixes wait for Fix #41, which asks you.')
    await click(line()?.querySelector('button[aria-label="Cancel Fix #43"]'))
    await act(async () => void (await flush()))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::handoff::stop').map((c) => c.payload)).toEqual([
      { id: 'h43', waiting: true },
    ])
    expect(line()?.textContent).not.toContain('#43')
    expect(document.activeElement).toBe(line())
    await click(btn('Answer Fix #41'))
    expect(openConversation).toHaveBeenCalled()
  })

  /** The page of #41, whose fix the worker says is at `state`, with nothing else in the line. */
  const alone = async (state: FixStatus['state'], why: string | null, a: Status['agent']) => {
    let fixes = [fix(41, { state, why })]
    let now = { ...base, deploys: [deploy(41)], check: null, pr: null, agent: a } as Status
    const h = await mount(() => now, ctx({ at: 'deploy', env: ENV, deploy: 'dep-41' }), {
      ...cloudAnswers({}),
      [READ]: () => says(fixes),
      'iii-cloud::handoff::stop': () => {
        fixes = [fix(41, { state: 'stopped' })]
        now = { ...now, agent: { ...(a as NonNullable<Status['agent']>), state: 'stopped' } }
        return { id: 'h41', stopping: false }
      },
    })
    Object.assign(h.host.chat as object, { openConversation: vi.fn() })
    await act(async () => void (await hubOf(h.host).refresh(true)))
    for (let i = 0; i < 5; i++) await flush()
    return h
  }
  const line = () => el.querySelector('section[aria-label="Fixes in line"]')

  it('one that asked has its end beside its chat, and the deployment is offered again (D-175)', async () => {
    const h = await alone('asking', null, { ...agent('done'), kind: 'deploy_fix', handoff_id: 'h41' })
    expect(line()?.textContent).toContain('Fix #41Asks you')
    expect(btn('Answer Fix #41')?.parentElement).toBe(btn('Cancel Fix #41')?.parentElement)
    await click(line()?.querySelector('button[aria-label="Cancel Fix #41"]'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::handoff::stop').map((c) => c.payload)).toEqual([
      { id: 'h41', waiting: true },
    ])
    // The worker tells of the hand-off that ended, and the page reads it.
    await act(async () => void (await hubOf(h.host).refresh(true)))
    expect(line()).toBeNull()
    expect(btn('Fix with your agent')).toBeTruthy()
  })

  it('one that did not fix it is tried again by the same button, and has nothing to cancel (contract D)', async () => {
    const h = await alone('failed', 'not_ready', { ...agent('done'), kind: 'deploy_fix', handoff_id: 'h41' })
    expect(line()).toBeNull()
    expect(btn('Fix with your agent')).toBeFalsy()
    await click(btn('Try again'))
    await act(async () => void (await flush()))
    const asked = h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload)
    expect(asked).toMatchObject([{ kind: 'deploy_fix', deployment_id: 'dep-41' }])
  })
})
