// Model, plain messages, the hub, chat cards and the form: no area owns these.
import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
// The shared cases the worker's Rust rule reads too.
import wayCases from '../../../tests/fixtures/deploy-way.json'
import setup from '../../page'
import { clock } from '../asked'
import { fixedDeploy } from '../CheckStage'
import { CloudPage } from '../CloudPage'
import { cardRecords } from '../fixtures'
import { agent, base, ENV, following, ready, secretRequests } from '../fixtures/base'
import { applyChange, forgetHubMemory, hubOf, useActions } from '../hub'
import {
  configDir,
  deployableCheck,
  deployOrigin,
  deployState,
  deployWay,
  listMayHideServing,
  liveOf,
  opensToPublic,
  plainMessage,
  runWords,
  servingId,
  settingWords,
  shortDate,
  whatWaits,
  whoLine,
  workerError,
} from '../model'
import type { ChangeEvent, Check, CloudDeployment, Deploy, Run, Status } from '../types'
import { fakeHost } from './host'
import { btn, click, ctx, el, flush, mount, root, text, ui, usePage } from './util'

usePage()

describe('how an environment deploys', () => {
  it('follows the cases the worker reads too', () => {
    expect(wayCases.length).toBeGreaterThanOrEqual(11)
    for (const c of wayCases) {
      const others = c.others.map((branch, i) => ({ name: `other-${i}`, branch }))
      const got = deployWay(c.default, c.env, [c.env, ...others])
      expect(got, c.case).toEqual(
        c.way === 'pull_request' ? { way: 'pull_request' } : { way: 'assisted', own: c.own, taken: c.taken },
      )
    }
  })
})

describe("what Deploy needs (the worker's check::is_deployable)", () => {
  it("is the worker's answer on the check; a ready check always can", () => {
    const notRun = { ...ready, ready: false, run: null, problems: [] }
    expect(deployableCheck({ ...notRun, deployable: true })).toBe(true)
    expect(deployableCheck({ ...notRun, deployable: false })).toBe(false)
    expect(deployableCheck({ ...ready, deployable: undefined })).toBe(true)
    expect(deployableCheck({ ...notRun, deployable: undefined })).toBe(false)
  })
})
describe('the header who-line (P5)', () => {
  it('names the person (name, else email) and the team with its role; an API key and signed out say so; never "as you"', () => {
    expect(whoLine(base)).toBe('you@example.com · team iii')
    const named = { ...base, connection: { ...base.connection, user: { id: 'u1', email: 'a@b.c', name: 'Ana' } } }
    expect(whoLine(named)).toBe('Ana · team iii')
    const key = { secret: 'K', team_id: base.connection.teams[0].id, environment_id: 'e' }
    expect(whoLine({ ...base, connection: { ...base.connection, api_key: key } })).toBe('API key · iii')
    expect(whoLine({ ...base, connection: { ...base.connection, status: 'signed_out' } })).toBe('Not signed in')
    expect(whoLine({ ...base, connection: { ...base.connection, status: 'expired' } })).toBe('Sign-in expired')
  })
})

describe('O1/O2: override words and the config folder', () => {
  it('says web in short words (serve, container, port, api.prefix, access); any other setting as compact JSON', () => {
    const web = { serve: 'container', container: 'web', port: 3000, access: 'team' }
    expect(settingWords('web', web)).toBe('serves web on 3000 · team only')
    expect(settingWords('web', { ...web, access: 'public', api: { prefix: '/api' } })).toBe(
      'serves web on 3000 · API under /api · public',
    )
    expect(settingWords('web', { serve: 'container', api: { prefix: null } })).toBe(
      'serves the detected container · no API prefix',
    )
    expect(settingWords('web', { serve: 'static', directory: 'dist' })).toBe('serves static files from dist')
    expect(settingWords('release', { worker: 'api', command: 'pnpm db:migrate' })).toBe(
      '{"worker":"api","command":"pnpm db:migrate"}',
    )
    expect(settingWords('web', null)).toBe('not set')
    expect(opensToPublic({ console: web, file: { ...web, access: 'public' } })).toBe(true)
    expect(opensToPublic({ console: { ...web, access: 'public' }, file: web })).toBe(false)
    expect(opensToPublic({ console: null, file: { ...web, access: 'public' } })).toBe(false)
  })

  it("reads the config folder from the problem's excerpt", () => {
    const at = (lines: string[]) =>
      ({ excerpt: { start_line: 1, lines } }) as unknown as Parameters<typeof configDir>[0]
    expect(configDir(at(['        name: fs', '        config:', '          directory: ./config']))).toBe('./config')
    expect(configDir(at(['  directory: "./conf"']))).toBe('./conf')
    expect(configDir(at(['  name: fs']))).toBeNull()
    expect(configDir(null)).toBeNull()
  })
})

describe('plain error messages', () => {
  it('drop a code prefix and never show the code as detail', async () => {
    const s = { ...base, check: ready }
    const run = {
      ...s.check!.run!,
      status: 'failed' as const,
      error: { stage: 'install' as const, code: 'CLOUD_ERROR', message: 'CLOUD_ERROR: boom' },
    }
    // The person moved on from "What goes" to the check: the screen remembers its step in the pane.
    ui.panes[`iii-cloud:deploy-step:t:${base.project!.environment!.id}`] = 'check'
    await mount(
      { ...s, check: { ...s.check!, ready: false, run } },
      { panelContext: { id: 1, pageId: 'iii-cloud', context: { at: 'deploy', env: '' } } },
    )
    // The row in evidence says it in plain words; the run's own stage says it again, with the way on.
    expect(text()).not.toContain('CLOUD_ERROR')
    await click(
      [...el.querySelectorAll('button.iii-cloud-pipe-step')].find((b) => b.textContent?.includes('Local run')),
    )
    expect(text()).toContain('iii cloud had a problem')
    expect(text()).not.toContain('CLOUD_ERROR')
  })
})

describe('one source per fact (the review, defects 1, 2 and 7)', () => {
  const dep = (over: Partial<Deploy>): Deploy => ({
    ...following,
    pr: null,
    approved_by_worker: false,
    from_console: false,
    check_id: null,
    ...over,
  })
  const cloud = (d: Deploy, over: Partial<CloudDeployment> = {}): CloudDeployment => ({
    id: d.id,
    number: d.number,
    environment_id: d.environment_id,
    type: d.type,
    status: 'ready',
    current: false,
    commit: { sha: d.commit.sha },
    triggered_by: { user_id: null, api_key_id: null },
    created_at: d.created_at,
    finished_at: null,
    ...over,
  })
  const at = (...ds: Deploy[]): Status => ({ ...base, deploys: ds })

  it('the same deployment reads the same wherever it is asked: local record alone, or with iii cloud, a push never "from the console"', () => {
    // A push: the worker's `from_console` is false for it (only a manual deploy from elsewhere is true), as the
    // live registry's pushes; its type says it is a push, never "this machine", whoever pushed.
    const push = dep({ id: 'p', type: 'push', from_console: false, checked_ready: false })
    const s = at(push)
    const alone = deployOrigin(s, push)
    expect(alone.line).toBe('a push to GitHub, not checked')
    expect(deployOrigin(s, push, cloud(push)).line).toBe(alone.line)
    expect(deployOrigin(s, { id: 'p', type: 'push' }, cloud(push)).line).toBe(alone.line)
    const teammate = cloud(push, { triggered_by: { user_id: 'u-sergio', api_key_id: null } })
    expect(deployOrigin(s, push, teammate).from).toBe('push')
    // Made by this worker: it was checked first, and an API key from iii cloud is still "you".
    const mine = dep({ id: 'm', type: 'manual', check_id: 'chk-1', checked_ready: true })
    const viaKey = cloud(mine, { triggered_by: { user_id: null, api_key_id: 'k' } })
    expect(deployOrigin(at(mine), mine, viaKey).line).toBe('you, from this machine · checked')
    expect(deployOrigin(at(mine), mine).line).toBe('you, from this machine · checked')
    // A merge, a console deployment, a teammate by name (iii cloud wins for who).
    const merged = dep({ id: 'g', pr: 12, approved_by_worker: true, checked_ready: true })
    expect(deployOrigin(at(merged), merged).line).toBe('you, from the merge of #12 · checked')
    const con = dep({ id: 'c', type: 'manual', from_console: true, checked_ready: false })
    const bruno = cloud(con, { triggered_by: { user_id: 'u-bruno', api_key_id: null } })
    const members = { members: [{ user: { id: 'u-bruno', email: 'b@x.y', name: 'bruno' } }] }
    expect(deployOrigin(at(con), con, bruno, members).line).toBe("bruno, from iii cloud's website, not checked")
    // Two people without a name are the same words, and two people.
    const nameless = { members: ['a', 'b'].map((id) => ({ user: { id, email: `${id}@x.y`, name: null } })) }
    const [one, two] = ['a', 'b'].map((user_id) =>
      deployOrigin(at(con), con, cloud(con, { triggered_by: { user_id, api_key_id: null } }), nameless as never),
    )
    expect([one.by, two.by]).toEqual(['a teammate', 'a teammate'])
    expect(one.who).not.toBe(two.who)
  })

  it('an older live deployment is Replaced, the one serving is Live, in the local record and in iii cloud', () => {
    const old = dep({ id: 'old', outcome: 'ready', status: 'ready' })
    const now = dep({ id: 'now', outcome: 'ready', status: 'ready' })
    expect(deployState(old, 'now')).toEqual({ label: 'Replaced', tone: 'ghost' })
    expect(deployState(now, 'now')).toEqual({ label: 'Live', tone: 'ok' })
    expect(deployState(cloud(old), 'now').label).toBe('Replaced')
    expect(deployState(cloud(now, { current: true })).label).toBe('Live')
    expect(deployState(dep({ outcome: 'canceled', status: 'canceled' })).label).toBe('Canceled')
    expect(deployState(dep({ outcome: 'failed', status: 'failed' })).label).toBe('Failed')
    expect(deployState(dep({ outcome: 'running', status: 'in_progress' })).label).toBe('Deploying')
  })

  it('a date is English whatever the browser language: it never asks the browser for its own', () => {
    const spy = vi.spyOn(Date.prototype, 'toLocaleDateString')
    expect(shortDate('2026-11-25T12:00:00Z')).toBe('25 Nov')
    expect(spy.mock.calls.every((c) => c[0] === 'en-GB')).toBe(true)
    spy.mockRestore()
    const time = vi.spyOn(Date.prototype, 'toLocaleTimeString')
    // Another day than today carries its date; today's is the time alone.
    expect(clock('2026-11-25T12:00:00Z')).toBe('25 Nov 09:00')
    expect(clock(new Date().toISOString())).toMatch(/^\d{2}:\d{2}$/)
    expect(time.mock.calls.every((c) => c[0] === 'en-GB')).toBe(true)
    time.mockRestore()
  })
})

describe('check events', () => {
  it('an older check does not replace the current one; a newer one does', async () => {
    const h = await mount(base, ctx({ at: 'deploy', env: ENV.id }))
    const cur = base.check!
    const fire = (c: typeof cur) =>
      act(async () =>
        h.handlers.get('iii::iii-cloud-ui::events::console-test')?.({
          kind: 'check',
          id: c.id,
          terminal: true,
          summary: '',
          record: c,
        }),
      )
    const older = {
      ...cur,
      id: 'chk-older',
      checked_at: new Date(Date.parse(cur.checked_at) - 60_000).toISOString(),
      ready: true,
      problems: [],
    }
    const title = () => el.querySelector('.iii-cloud-cs-verdict > span')?.textContent
    expect(title()).toBe('4 problems before production · 2 are yours')
    await fire(older)
    expect(title()).toBe('4 problems before production · 2 are yours')
    await fire({
      ...cur,
      id: 'chk-newer',
      checked_at: new Date(Date.parse(cur.checked_at) + 60_000).toISOString(),
      ready: true,
      problems: [],
    })
    expect(title()).toBe('3c4d2e0 passed · production deploys through a pull request')
  })
})

describe('final core fields', () => {
  it('the new codes read as plain sentences', () => {
    for (const code of ['NO_COMMITS', 'NEEDS_BROWSER_SIGN_IN']) {
      const m = plainMessage({ code, message: `${code}: raw` })
      expect(m).not.toContain(code)
      expect(m.length).toBeGreaterThan(30)
    }
    expect(plainMessage({ code: 'NO_COMMITS', message: 'x' })).toContain('Commit something first')
    // whatWaits: a real question waits on the person; a chat that never started does not.
    const w = (q: string) =>
      whatWaits({ ...base, secrets: [], deploys: [], agent: { ...agent('waiting_for_you'), question: q } })
    expect(w('Keep path://?')).toContain('your agent has a question')
    expect(w("The chat didn't start. Hand it off again from the page.")).toEqual([])
    // A run error whose message is long is still worded; only the engine's own sentence is "needs the worker".
    const long = `COMPOSE_FAILED: ${'x'.repeat(300)}`
    expect(runWords({ code: 'COMPOSE_FAILED', message: long })).toMatch(/^x+…$/)
    expect(plainMessage({ code: 'COMPOSE_FAILED', message: long })).toBe('Something went wrong. Try again in a moment.')
    expect(plainMessage({ code: 'X', message: 'Function foo::bar not found in your plan' })).not.toContain('worker')
    // A function no worker registers: the worker to add, never the function id.
    const gone = plainMessage({
      code: 'function_not_found',
      message: 'Function harness::projects::list not found in namespace default',
    })
    expect(gone).toBe('This needs the harness worker. Add it to this project and reload.')
    expect(gone).not.toContain('::')
    // A git failure shows its first line, whatever language git speaks; the identity refusal shows as it is.
    const merge = {
      code: 'GIT_FAILED',
      message:
        "GIT_FAILED: git merge: Identidade do committer desconhecida\n\n*** Por favor, me diga quem você é.\nfatal: não foi possível autodetectar o endereço de e-mail (obtido 'x@Mac.(none)')",
    }
    expect(plainMessage(merge)).toBe('git merge: Identidade do committer desconhecida')
    expect(runWords(merge)).toBe('git merge: Identidade do committer desconhecida')
    expect(plainMessage({ code: 'GH_FAILED', message: 'gh: HTTP 502\nmore' })).toBe('gh: HTTP 502')
    expect(plainMessage({ code: 'GIT_FAILED', message: 'x\nstderr' })).toBe('x')
    const who = plainMessage({ code: 'GIT_IDENTITY_MISSING', message: 'GIT_IDENTITY_MISSING: Git here has no name.' })
    expect(who).toContain('git config --global user.email')
    expect(plainMessage({ code: 'NOT_SAVED', message: 'x' })).toContain("this API key can't write variables")
    expect(plainMessage({ code: 'RUN_PANIC', message: 'x' })).toBe('The run stopped unexpectedly. Run it again.')
    expect(plainMessage({ code: 'PR_HEAD_CHANGED', message: 'x' })).toBe(
      'The pull request changed after the check. Check again.',
    )
    // RUN_BUSY keeps the worker's own sentence, with the clock in it.
    expect(
      plainMessage({
        code: 'RUN_BUSY',
        message: 'A local run (run r-1a2b3c) is going since 14:03. Wait for it, or stop it on the page.',
      }),
    ).toBe('A local run (run r-1a2b3c) is going since 14:03. Wait for it, or stop it on the page.')
    expect(plainMessage({ code: 'RUN_TIMEOUT_SETUP', message: 'x' })).toContain('ran out of time while installing')
    expect(plainMessage({ code: 'ENGINE_VERSION_NOT_COMPARED', message: 'x' })).toContain('compared')
  })

  it('workerError strips the agent-facing " (HTTP n)" and " Fix: ..." from the message', () => {
    const e = workerError(
      null,
      'NO_ENVIRONMENT',
      'No environment is selected. (HTTP 409) Fix: Call iii-cloud::project::use.',
    )
    expect(e).toEqual({
      code: 'NO_ENVIRONMENT',
      message: 'No environment is selected.',
      status: 409,
      fix: 'Call iii-cloud::project::use.',
    })
    const own = workerError(null, 'NO_ACCESS', 'You are not a member of team acme. (HTTP 403)')
    expect(plainMessage(own)).toBe('You are not a member of team acme.')
    expect(workerError(null, 'X', 'Plain.').fix).toBeUndefined()
  })
})

describe("codes that keep the worker's own words", () => {
  it("its plain sentence when it sends one; the page's own when it is empty or raw", () => {
    const own = {
      PROJECT_DELETED: 'billing no longer exists in iii cloud.',
      MERGE_IN_PROGRESS: 'A merge is still open in ~/w.',
      NO_ACCESS: 'You are not a member of team acme.',
      OWN_BRANCH_TAKEN:
        "GitHub already has a branch iii-cloud/test with other commits. Delete it, or set test's branch in iii cloud. Nothing changed.",
      BRANCH_NOT_MOVED:
        'test could not move to its own branch iii-cloud/test (iii cloud answered 403). Nothing was deployed. Deploy again to retry.',
    }
    for (const [code, message] of Object.entries(own)) {
      expect(plainMessage({ code, message })).toBe(message)
      expect(plainMessage({ code, message: `${code}: ${message}` })).toBe(message)
      const fallback = plainMessage({ code, message: '' })
      expect(fallback).not.toBe('Something went wrong. Try again in a moment.')
      expect(plainMessage({ code, message: 'fatal: not a git repository\nat x' })).toBe(fallback)
    }
  })
})

describe('live data', () => {
  it('upserts a deploy event into the page and observes once per tab', async () => {
    const h = await mount(base, ctx({ at: 'deploy', env: ENV.id, deploy: following.id }))
    // The header's bell observes the alerts book too: that is its own listener.
    expect(h.observed.filter((o) => o.source === 'iii-cloud::on-change')).toEqual([
      { source: 'iii-cloud::on-change', target: 'iii::iii-cloud-ui::events::console-test' },
    ])
    expect(text()).not.toContain('7a1f3b2')
    const ev: ChangeEvent = {
      kind: 'deploy',
      id: 'dep-7a1f3b2',
      terminal: false,
      summary: '',
      record: following,
    }
    await act(async () => h.handlers.get('iii::iii-cloud-ui::events::console-test')?.(ev))
    expect(text()).toContain('7a1f3b2')
    expect(text()).toContain('Deploying')
  })
})

describe('board 11: chat cards', () => {
  const env = (output: unknown, functionId: string, extra: Partial<FunctionCallMessage> = {}): FunctionCallMessage => ({
    id: 'm1',
    role: 'function-call',
    functionId,
    input: {},
    output,
    createdAt: 0,
    ...extra,
  })
  const wrap = (details: unknown) => ({ content: [{ type: 'text', text: '{}' }], details })
  async function registered(status = { ...base, check: ready, secrets: [secretRequests[0]], deploys: [following] }) {
    const h = fakeHost(status)
    setup(h.host)
    const renderer = (h.host.functionCalls.register as ReturnType<typeof vi.fn>).mock.calls[0][0]
    return { h, renderer }
  }
  const show = async (node: unknown) => {
    await act(async () => root.render(node as never))
    await flush()
  }
  it('registers the page, the five renderers, the form and the palette command', async () => {
    const { h, renderer } = await registered()
    expect((h.host.pages.register as ReturnType<typeof vi.fn>).mock.calls[0][0]).toMatchObject({
      id: 'iii-cloud',
      title: 'iii cloud',
      configurationId: 'iii-cloud',
    })
    expect((h.host.configForms.register as ReturnType<typeof vi.fn>).mock.calls[0][0]).toBe('iii-cloud')
    expect(
      (h.host.commands as unknown as { register: ReturnType<typeof vi.fn> }).register.mock.calls[0][1][0].title,
    ).toBe('Open iii cloud')
    for (const n of ['connect', 'check', 'secret', 'deploy', 'watch'])
      expect(renderer.isMatch(`iii-cloud::${n}`)).toBe(true)
    expect(renderer.isMatch('iii-cloud::status')).toBe(false)
    expect(renderer.metadata).toEqual({ display: true })
  })

  it('error envelopes and non-records fall through to the host', async () => {
    const { renderer } = await registered()
    expect(renderer.tryRender(env({ error: { message: 'x' } }, 'iii-cloud::check'))).toBeNull()
    expect(renderer.tryRender(env(wrap({ nope: 1 }), 'iii-cloud::deploy'))).toBeNull()
    expect(renderer.tryRender(env('not json', 'iii-cloud::secret'))).toBeNull()
    expect(renderer.tryRenderDisplay(env(undefined, 'iii-cloud::check'))).toBeNull()
  })

  it('connect waiting and signed in', async () => {
    const { renderer } = await registered()
    await show(renderer.tryRender(env(wrap(cardRecords.waiting), 'iii-cloud::connect')))
    expect(text()).toContain('iii-cloud::connect')
    expect(text()).toContain('Waiting for you')
    expect(text()).toContain('cloud.iii.dev/device')
    expect(text()).toContain('WXYZ-1234')
    await show(renderer.tryRender(env(JSON.stringify(wrap(cardRecords.connect)), 'iii-cloud::connect')))
    expect(text()).toContain('Signed in')
  })

  it('check not ready opens the check; ready opens the run, both on the check and deploy screen of the environment', async () => {
    const { h, renderer } = await registered()
    await show(renderer.tryRender(env(wrap(cardRecords.checkBlocked), 'iii-cloud::check')))
    expect(text()).toContain('Not ready')
    expect(text()).toContain('registry/production')
    expect(text()).toContain('commit 3c4d2e0')
    expect(text()).toContain("iii cloud's plan: 3 to fix, at least")
    expect(text()).toContain('Checks on this machine: 2 problems lock Deploy')
    expect(text()).toContain('2 need your decision')
    const check = (c: { environment_id: string }) => ({ at: 'deploy', env: c.environment_id })
    await click(btn('Open the check'))
    expect(h.open).toHaveBeenCalledWith({ pageId: 'iii-cloud', context: check(cardRecords.checkBlocked) })
    await show(renderer.tryRenderDisplay(env(wrap(cardRecords.checkReady), 'iii-cloud::check')))
    expect(text()).toContain("iii cloud's plan is clean")
    expect(text()).toContain('Local run: 3 of 3 workers, 14 routes, healthcheck 200')
    await click(btn('See the local run'))
    expect(h.open).toHaveBeenLastCalledWith({ pageId: 'iii-cloud', context: check(cardRecords.checkReady) })
  })

  it('MOT-6329: a check that only lacks its local run reads as on the page: the plan passed, and what the run waits for', async () => {
    const { renderer } = await registered()
    const token = {
      ...cardRecords.checkBlocked.problems[0],
      id: 'p-token',
      source: 'check_here' as const,
      code: 'LOCAL_VARIABLE_UNSET',
      severity: 'block' as const,
      owner: 'person' as const,
      title: 'GH_TOKEN has no value here',
      detail: null,
    }
    const note = { ...token, id: 'p-note', code: 'NO_HEALTHCHECK', severity: 'info' as const, title: 'A note' }
    const waiting = {
      ...cardRecords.checkReady,
      id: 'chk-waits',
      ready: false,
      deployable: true,
      run: null,
      here: { ...cardRecords.checkReady.here, problems: 1 },
      problems: [token, note],
    }
    await show(renderer.tryRender(env(wrap(waiting), 'iii-cloud::check')))
    expect(text()).toContain('Plan passed')
    expect(text()).not.toContain('Not ready')
    expect(text()).toContain("iii cloud's plan is clean")
    expect(text()).toContain('Local run: waits for GH_TOKEN')
    // Nothing there locks Deploy, and a value for the local run is no decision about it.
    expect(text()).not.toContain('Checks on this machine')
    expect(text()).not.toContain('need your decision')
    // A secret iii cloud needs a value for still locks Deploy once skipped (the worker keeps it a block).
    const skipped = { ...token, source: 'cloud_plan' as const, code: 'SECRET_MISSING', skipped: true }
    const secret = { ...waiting, id: 'chk-skipped', deployable: false, problems: [skipped] }
    await show(renderer.tryRender(env(wrap(secret), 'iii-cloud::check')))
    expect(text()).toContain('1 needs your decision')
    const notRun = { ...waiting, id: 'chk-not-run', problems: [note] }
    await show(renderer.tryRender(env(wrap(notRun), 'iii-cloud::check')))
    expect(text()).toContain('Local run: not run yet')
  })

  it('a check card turns ready when the hub gets the record of the same id', async () => {
    const { h, renderer } = await registered()
    await show(renderer.tryRender(env(wrap(cardRecords.checkBlocked), 'iii-cloud::check')))
    expect(text()).toContain('Not ready')
    const ev: ChangeEvent = {
      kind: 'check',
      id: cardRecords.checkBlocked.id,
      terminal: true,
      summary: '',
      record: {
        ...cardRecords.checkBlocked,
        ready: true,
        problems: [],
        plan: { ...cardRecords.checkBlocked.plan, blocking: 0, status: 'clean' },
      },
    }
    await act(async () => h.handlers.get('iii::iii-cloud-ui::events::console-test')?.(ev))
    expect(text()).toContain('Ready')
    expect(text()).not.toContain('Not ready')
  })

  it('secret card never shows a value and opens Secrets & variables', async () => {
    const { h, renderer } = await registered()
    await show(renderer.tryRender(env(wrap(cardRecords.secret), 'iii-cloud::secret')))
    expect(text()).toContain('SESSION_SECRET')
    expect(text()).toContain('type it on the iii cloud page; the value never comes back to this chat')
    await click(btn('Secrets & variables'))
    expect(h.open).toHaveBeenCalledWith({
      pageId: 'iii-cloud',
      context: { at: 'secrets', env: cardRecords.secret.environment_id },
    })
  })

  it('watch card: live stage lines, then failed; it opens the deploy on its environment', async () => {
    const { h, renderer } = await registered()
    await show(renderer.tryRender(env(wrap(cardRecords.watch), 'iii-cloud::watch')))
    expect(text()).toContain('iii-cloud::watch')
    expect(text()).toContain('Deploying')
    expect(text()).toContain('Workers: 2 of 3 ready')
    expect(text()).toMatch(/Release command · 22(\.0)?s/)
    // A deployment going is followed in the Deploy place.
    await click(btn(`Watch deployment #${cardRecords.watch.number}`))
    expect(h.open).toHaveBeenCalledWith({
      pageId: 'iii-cloud',
      context: { at: 'deploy', env: cardRecords.watch.environment_id, deploy: cardRecords.watch.id },
    })
    await show(renderer.tryRender(env(wrap(cardRecords.failed), 'iii-cloud::deploy')))
    expect(text()).toContain('Failed')
    expect(text()).toContain('Workers: registry ran out of memory')
    await click(btn('Open the deployment'))
    expect(h.open).toHaveBeenCalledWith({
      pageId: 'iii-cloud',
      context: { at: 'env', env: cardRecords.failed.environment_id, deploy: cardRecords.failed.id },
    })
  })
})

describe('configuration form', () => {
  it('shows defaults without writing them, edits surgically, keeps unknown keys', async () => {
    const h = fakeHost(base)
    setup(h.host)
    const Form = (h.host.configForms.register as ReturnType<typeof vi.fn>).mock.calls[0][1]
    const onChange = vi.fn()
    await act(async () =>
      root.render(
        <Form id="iii-cloud" schema={null} value={{ merge_method: 'rebase', future: { a: 1 } }} onChange={onChange} />,
      ),
    )
    await flush()
    expect(text()).toContain('Cloud URL')
    expect(text()).toContain('detected 0.27.0 · cloud engine 0.27.0')
    expect(text()).toMatch(/Signed in as \S+@\S+ · browser/)
    expect(text()).not.toContain('you@example.com')
    expect((el.querySelector('#iii-cloud-url') as HTMLInputElement).value).toBe('https://cloud.iii.dev')
    expect((el.querySelector('#iii-cloud-timeout') as HTMLInputElement).value).toBe('900')
    expect(el.querySelector('#iii-cloud-pg')).toBeNull()
    const data = el.querySelector('#iii-cloud-data') as HTMLInputElement
    expect(data.value).toBe('data/iii-cloud')
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(data, 'data/elsewhere')
      data.dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(onChange).toHaveBeenLastCalledWith({
      merge_method: 'rebase',
      future: { a: 1 },
      data_dir: 'data/elsewhere',
    })
  })
})

describe('the hub keeps what a page that is gone cannot', () => {
  const refusal = { code: 'MERGE_CONFLICT', message: 'x' }
  const grab = async (host: Host) => {
    const ref: { current: ReturnType<typeof useActions> | null } = { current: null }
    const Caller = () => {
      ref.current = useActions(host)
      return null
    }
    await act(async () => root.render(<Caller />))
    return ref as { current: ReturnType<typeof useActions> }
  }
  const staging: Status = {
    ...base,
    project: {
      ...base.project!,
      environment: { ...base.project!.environment!, id: 'e-staging', name: 'staging' },
    },
  }

  it("a check record of the environment replaces the refusal kept for it; another environment's record does not", async () => {
    const h = fakeHost(base)
    const hub = hubOf(h.host)
    hub.subscribe(() => undefined)
    hub.setCheckError(ENV.id, refusal)
    hub.setCheckError('e-other', refusal)
    await act(async () => hub.refresh(false))
    const handler = h.handlers.get('iii::iii-cloud-ui::events::console-test')
    handler?.({ kind: 'check', id: 'c9', terminal: true, summary: '', record: { ...ready, environment_id: ENV.id } })
    expect(hub.checkError(ENV.id)).toBeNull()
    expect(hub.checkError('e-other')).not.toBeNull()
  })

  it('a refusal is kept for the environment the call was made for, not the one selected when it fails', async () => {
    let status: Status = base
    let reject: (e: Error) => void = () => undefined
    const h = fakeHost(() => status, {
      'iii-cloud::check': () => new Promise((_, r) => (reject = r)),
    })
    const hub = hubOf(h.host)
    await act(async () => hub.refresh(false))
    const a = await grab(h.host)
    let done: Promise<unknown> = Promise.resolve()
    await act(async () => {
      done = a.current.call('check', 'iii-cloud::check', {})
    })
    status = staging
    await act(async () => hub.refresh(true))
    await act(async () => {
      reject(Object.assign(new Error('x'), { code: 'MERGE_CONFLICT' }))
      await done
    })
    expect(hub.checkError(ENV.id)).not.toBeNull()
    expect(hub.checkError('e-staging')).toBeNull()
  })

  it('the environment a use selected lasts only until the next status, whatever it reports', async () => {
    const h = fakeHost(base)
    const hub = hubOf(h.host)
    await act(async () => hub.refresh(false))
    // A use selected e-x (its call named it); the status that follows reports another one (the worker fell back).
    hub.used('e-x')
    expect(hub.selectedEnv()).toBe('e-x')
    await act(async () => hub.refresh(true))
    expect(hub.selectedEnv()).toBe(ENV.id)
  })

  it('the hub takes its storage listener off when the last subscriber leaves, not before', () => {
    const add = vi.spyOn(window, 'addEventListener')
    const remove = vi.spyOn(window, 'removeEventListener')
    const ours = (spy: typeof add) => spy.mock.calls.filter((c) => c[0] === 'storage').length
    const hub = hubOf(fakeHost(base).host)
    const first = hub.subscribe(() => undefined)
    const second = hub.subscribe(() => undefined)
    expect(ours(add)).toBe(1)
    first()
    expect(ours(remove)).toBe(0)
    second()
    expect(ours(remove)).toBe(1)
    add.mockRestore()
    remove.mockRestore()
  })

  it("another tab's mark (a storage event) is read again by this one", () => {
    const hub = hubOf(fakeHost(base).host)
    const seen = vi.fn()
    hub.subscribe(seen)
    window.dispatchEvent(new StorageEvent('storage', { key: 'iii-cloud:picked:e1' }))
    expect(seen).toHaveBeenCalled()
    seen.mockClear()
    window.dispatchEvent(new StorageEvent('storage', { key: 'someone-else' }))
    expect(seen).not.toHaveBeenCalled()
  })

  it('liveOf: no current row but something was live (a rollback beyond the first page) is Live with no sha; only failed rows is nothing live', () => {
    const row = (status: string) =>
      ({ id: 'x', number: 1, status, current: false, commit: { sha: 'abc' } }) as unknown as CloudDeployment
    // A replaced row never served: push #1 waits, push #2 replaces it, #2 is canceled: nothing is live.
    expect(liveOf([row('canceled'), row('replaced')])).toMatchObject({ label: 'Nothing live yet' })
    expect(liveOf([row('replaced')])).toMatchObject({ label: 'Nothing live yet' })
    expect(liveOf([row('ready')])).toMatchObject({ label: 'Live', sha: null })
    expect(liveOf([row('failed')])).toMatchObject({ label: 'Last deployment failed' })
    expect(liveOf([row('canceled')])).toMatchObject({ label: 'Nothing live yet' })
    expect(liveOf([{ ...row('ready'), current: true }])).toMatchObject({ label: 'Live', sha: 'abc' })
  })

  it('liveOf and the footer share one rule: a first page of replaced rows with a next page may hide what serves', () => {
    const row = (status: string) =>
      ({ id: 'x', number: 1, status, current: false, commit: { sha: 'abc' } }) as unknown as CloudDeployment
    const page = [row('canceled'), row('replaced'), row('replaced')]
    // dev serves #3 beyond the first page: the screens say Live (no sha), as the footer says it serves something unseen
    expect(liveOf(page, 'next-page')).toMatchObject({ label: 'Live', sha: null })
    expect(listMayHideServing({ deployments: page, next_cursor: 'next-page' })).toBe(true)
    // without a next page the same rows mean nothing was ever live, for both
    expect(liveOf(page, null)).toMatchObject({ label: 'Nothing live yet' })
    expect(listMayHideServing({ deployments: page, next_cursor: null })).toBe(false)
  })

  it('the pick and the stop survive a reload (only storage carries them); a check call that is answered drops the pick', async () => {
    // A working storage (this test environment's is absent) and a reload that forgets everything but it.
    const store = new Map<string, string>()
    vi.stubGlobal('localStorage', {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    })
    const h = fakeHost(base, { 'iii-cloud::check': base.check })
    const hub = hubOf(h.host)
    hub.subscribe(() => undefined)
    await act(async () => hub.refresh(false))
    const a = await grab(h.host)
    hub.setPickedManifest(ENV.id, 'api/pick.yaml')
    hub.markStopped(ENV.id, true)
    forgetHubMemory()
    const fresh = hubOf(fakeHost(base).host)
    expect(fresh.pickedManifest(ENV.id)).toBe('api/pick.yaml')
    expect(fresh.stopped(ENV.id)).toBe(true)
    await act(async () => {
      await a.current.call('check', 'iii-cloud::check', {})
    })
    expect(hub.pickedManifest(ENV.id)).toBeNull()
    fresh.markStopped(ENV.id, false)
    forgetHubMemory()
    expect(hubOf(fakeHost(base).host).stopped(ENV.id)).toBe(false)
    expect(store.size).toBe(0)
    vi.unstubAllGlobals()
  })

  it('a refused check keeps the pick for the retry', async () => {
    const h = fakeHost(base, {
      'iii-cloud::check': () => Promise.reject(Object.assign(new Error('x'), { code: 'MERGE_CONFLICT' })),
    })
    const hub = hubOf(h.host)
    await act(async () => hub.refresh(false))
    const a = await grab(h.host)
    hub.setPickedManifest(ENV.id, 'api/pick.yaml')
    await act(async () => {
      await a.current.call('check', 'iii-cloud::check', {})
    })
    expect(hub.pickedManifest(ENV.id)).toBe('api/pick.yaml')
  })

  it('checking is counted per environment: another one is not checking, an unnamed one counts for all', () => {
    const hub = hubOf(fakeHost(base).host)
    hub.checking(1, 'e-a')
    expect(hub.get().checking).toEqual({ 'e-a': 1 })
    hub.checking(1, 'e-a')
    hub.checking(-1, 'e-a')
    expect(hub.get().checking).toEqual({ 'e-a': 1 })
    hub.checking(-1, 'e-a')
    expect(hub.get().checking).toEqual({})
    hub.checking(1)
    expect(hub.get().checking).toEqual({ '': 1 })
    hub.checking(-1)
    expect(hub.get().checking).toEqual({})
  })

  it("a run event is matched by the run id: a check that carries an earlier check's run still gets its updates", () => {
    const run = { ...base.check!.run!, id: 'run-old', check_id: 'chk-old', status: 'running' as const }
    const shown = { ...base.check!, id: 'chk-new', run }
    const s: Status = { ...base, check: shown }
    const ended = { ...run, status: 'passed' as const }
    const ev = (r: Run) => ({ kind: 'run', id: r.id, terminal: false, summary: '', record: r }) as ChangeEvent
    expect(applyChange(s, ev(ended)).check?.run?.status).toBe('passed')
    // another check's run, not the shown one: left alone
    const other = { ...ended, id: 'run-other', check_id: 'chk-other' }
    expect(applyChange(s, ev(other)).check?.run?.id).toBe('run-old')
  })

  it('an event that comes without the lines of its log has them read by the status', async () => {
    const lines = ['the bank refused copper-lantern']
    const whole = { ...base.deploys[0], log_tail: lines, unhidden: "`.env` couldn't be read whole" }
    const h = fakeHost(() => ({ ...base, deploys: [whole] }))
    const hub = hubOf(h.host)
    const off = hub.subscribe(() => undefined)
    await act(async () => hub.refresh(false))
    const reads = () => h.calls.filter((c) => c.id === 'iii-cloud::status').length
    const before = reads()
    const send = (record: Deploy) =>
      h.handlers.get('iii::iii-cloud-ui::events::console-test')?.({
        kind: 'deploy',
        id: record.id,
        terminal: true,
        summary: '',
        record,
      } as ChangeEvent)
    await act(async () => send({ ...whole, unhidden: undefined }))
    expect(reads()).toBe(before)
    await act(async () => send({ ...whole, log_tail: [] }))
    await flush()
    expect(reads()).toBe(before + 1)
    expect(hub.get().status?.deploys[0].log_tail).toEqual(lines)
    // Some of a line only.
    await act(async () => send({ ...whole, unhidden: undefined, log_tail: ['the bank refused [redacted]'] }))
    await flush()
    expect(reads()).toBe(before + 2)
    expect(hub.get().status?.deploys[0].log_tail).toEqual(lines)
    off()
  })

  it("a new check keeps the values lock until the worker's status says whether it is after the saved values", async () => {
    const shown = { ...base.check!, id: 'chk-1', checked_at: '2026-12-01T10:00:00.000Z' }
    const newer = { ...shown, id: 'chk-2', checked_at: '2026-12-01T10:05:00.000Z' }
    let answer: Status = { ...base, check: shown, check_values_changed: true }
    const h = fakeHost(() => answer)
    const hub = hubOf(h.host)
    const off = hub.subscribe(() => undefined)
    await act(async () => hub.refresh(false))
    const reads = () => h.calls.filter((c) => c.id === 'iii-cloud::status').length
    const before = reads()
    const ev = (c: Check) => ({ kind: 'check', id: c.id, terminal: true, summary: '', record: c }) as ChangeEvent
    const send = (c: Check) => h.handlers.get('iii::iii-cloud-ui::events::console-test')?.(ev(c))
    // The same check again: nothing to ask.
    await act(async () => send({ ...shown, ready: true }))
    expect(reads()).toBe(before)
    // The worker still says the new check is before the saved values: Deploy stays locked.
    answer = { ...base, check: newer, check_values_changed: true }
    let seen: Status | null = null
    await act(async () => {
      send(newer)
      seen = hub.get().status
    })
    expect(seen!.check?.id).toBe('chk-2')
    expect(seen!.check_values_changed).toBe(true)
    await flush()
    expect(reads()).toBe(before + 1)
    expect(hub.get().status?.check_values_changed).toBe(true)
    // A check after the save: the status read it brings unlocks it.
    const after = { ...shown, id: 'chk-3', checked_at: '2026-12-01T10:10:00.000Z' }
    answer = { ...base, check: after, check_values_changed: false }
    await act(async () => send(after))
    await flush()
    expect(reads()).toBe(before + 2)
    expect(hub.get().status?.check?.id).toBe('chk-3')
    expect(hub.get().status?.check_values_changed).toBe(false)
    off()
  })

  it("with iii cloud's list read and no current row, no deployment is named as serving", () => {
    const row = (id: string, current: boolean) => ({ id, number: 1, current }) as unknown as CloudDeployment
    // The worker knows a ready deployment (#older); the list (a rollback beyond its first page) has no current row.
    const known: Status = { ...base, deploys: [{ ...following, outcome: 'ready', environment_id: ENV.id }] }
    expect(servingId(known, ENV.id, [row('a', false)])).toBeNull()
    expect(servingId(known, ENV.id, [row('a', true), row('b', false)])).toBe('a')
    // without the list, the worker's own newest ready deployment stands in
    expect(servingId(known, ENV.id)).toBe(following.id)
  })
})

describe('Host without optional slots', () => {
  it('renders the page with no panels, chat or commands', async () => {
    const h = fakeHost(base)
    const bare = { ...h.host, panels: undefined, chat: undefined, commands: undefined } as unknown as Host
    await act(async () =>
      root.render(<CloudPage host={bare} panelSide="left" tabId="" {...ctx({ at: 'deploy', env: ENV.id })} />),
    )
    await flush()
    expect(el.querySelector('.iii-cloud-cs-verdict > span')?.textContent).toBe(
      '4 problems before production · 2 are yours',
    )
  })
})

describe('the deployment a deploy-fix agent is on', () => {
  const d = (id: string, outcome: string) => ({ id, environment_id: ENV.id, outcome, number: 1, commit: { sha: id } })
  const on = (named: string) =>
    ({
      ...base,
      agent: { state: 'working', kind: 'deploy_fix' },
      handoff_brief: { kind: 'deploy_fix', deploy: { id: named } },
      deploys: [d('live', 'ready'), d('old', 'failed')],
    }) as unknown as Status

  it('is the failed one its hand-off names; one that serves ("keeps restarting") is no failure to fix', () => {
    expect(fixedDeploy(on('old'), ENV.id)?.id).toBe('old')
    expect(fixedDeploy(on('live'), ENV.id)).toBeUndefined()
  })
})

describe('one name per local-run step', () => {
  it('the failed stage is named as its step list names it', async () => {
    const { stageLabel } = await import('../model')
    expect(stageLabel('build')).toBe('Build the workers')
  })
})
