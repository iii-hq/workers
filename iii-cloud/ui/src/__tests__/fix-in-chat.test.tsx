// The fix of a conversation, above the box where the person writes (D-229): the button of Needs you, and the way up.
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import setup from '../../page'
import { fixInChat } from '../FixInChat'
import type { FixStatus } from '../fixLine'
import { base, failedDeploy, ready } from '../fixtures/base'
import { EVENTS_FN } from '../model'
import type { Deploy, Status } from '../types'
import { fakeHost } from './host'
import { btn, click, el, flush, root, text, usePage } from './util'

usePage()

const LIST = 'control-plane::attention::list'
const GET = 'control-plane::attention::get'
const RESPOND = 'control-plane::attention::respond'
const DETAIL = 'control-plane::activities::get'
const ENV = base.project!.environment!.id
const CHAT = 'chat-41'
const TEAM = base.project!.team!.id
const fix = (over: Partial<FixStatus> = {}): FixStatus => ({
  handoff_id: 'h41',
  session_id: CHAT,
  environment_id: ENV,
  deployment_id: 'd41',
  deployment_number: 41,
  state: 'ready',
  why: null,
  files: 2,
  commit: ready.commit,
  check_id: 'chk-41',
  checked_at: '2026-12-24T20:00:00Z',
  ...over,
})
const item = (over: Record<string, unknown> = {}, commit = ready.commit) => ({
  id: 'control-plane:fix:1',
  title: 'Fix ready · 2 files',
  description: 'Checked on this machine. Deploy it to get your change live in production.',
  subject: { type: 'fix', value: JSON.stringify({ environment: ENV, about: 'd41', commit }) },
  actions: [
    { id: 'deploy', label: 'Deploy the fix', style: 'primary' },
    { id: 'dismiss', label: 'Dismiss' },
  ],
  created_at: 1,
  ...over,
})
const stage = (name: string, status: string) => ({ name, status, detail: null, started_at: null, finished_at: null })
/** The deployment that took it: the merge made a commit of its own, and its check says whose it is. */
const deploy = (over: Partial<Deploy> = {}): Deploy => ({
  ...failedDeploy,
  id: 'd42',
  number: 42,
  environment_id: ENV,
  commit: { sha: 'f'.repeat(40), message: null },
  check_id: 'chk-41',
  status: 'in_progress',
  outcome: 'running',
  error: null,
  failure: null,
  stages: [stage('validation', 'passed'), stage('build', 'running'), stage('workers', 'pending')],
  ...over,
})
const quiet: Status = { ...base, agent: null, deploys: [], running_deploys: [] }

/** The folder's project as the machine knows it, with what each environment runs. */
const linked = (...environments: object[]) => ({
  folders: [
    {
      projects: [
        { id: 'p-api', team_id: TEAM, environments: environments.map((e) => ({ url: null, current: null, ...e })) },
      ],
    },
  ],
})

async function show(
  fixes: FixStatus[],
  answers: Record<string, unknown> = {},
  status: Status | (() => Status) = quiet,
  chat: object = {},
) {
  const h = fakeHost(status, {
    'iii-cloud::project::status': { fixes, ...linked({ id: ENV, name: 'live', production: true }) },
    [LIST]: { items: [] },
    ...answers,
  })
  Object.assign(h.host.chat as object, chat)
  const { render: Bar } = fixInChat(h.host)
  await act(async () => root.render(<Bar sessionId={CHAT} isStreaming={false} />))
  await settle()
  return h
}
const settle = async () => {
  for (let i = 0; i < 6; i++) await flush()
}
const tell = (h: ReturnType<typeof fakeHost>, kind: string, id: string, record: unknown, rev = 1) =>
  act(async () => h.handlers.get(`${EVENTS_FN}::console-test`)?.({ kind, id, record, rev }))
/** Needs you changed: an item came, or was closed. */
const itemsMoved = (h: ReturnType<typeof fakeHost>) =>
  act(async () => h.handlers.get([...h.handlers.keys()].find((k) => k.startsWith(`${EVENTS_FN}-fix-`)) ?? '')?.({}))
const steps = () => [...el.querySelectorAll('.iii-cloud-fixbar-steps > i')].map((i) => i.getAttribute('data-tone'))

/** The panel is on another project (D-233): of this fix's environment it has only the lists of every project. */
const elsewhere: Status = {
  ...quiet,
  project: {
    ...base.project!,
    environment: { ...base.project!.environment!, id: 'env-shop' },
    environments: [{ ...base.project!.environments[0], id: 'env-shop', name: 'production' }],
  },
}
const from = (d: Deploy) => ({
  deploy: d,
  cloud_project_id: 'p-api',
  project_name: 'loja-api',
  repository: 'ada/loja-api',
  environment_name: 'live',
  path: '/w/loja-api',
})
const live = deploy({ status: 'ready', outcome: 'ready' })

describe('the fix of a conversation, with the panel on another project (D-233)', () => {
  it('its way up is followed to the end, and the end stays', async () => {
    let now: Status = { ...elsewhere, running_deploys: [from(deploy())] }
    const h = await show([fix()], {}, () => now)
    expect(text()).toContain('Deploying #42 · live')
    expect(steps()).toEqual(['ok', 'live', 'edge'])
    const further = deploy({
      stages: [stage('validation', 'passed'), stage('build', 'passed'), stage('workers', 'running')],
    })
    // The first one read here has the status read again; from then on each step comes with its event alone.
    await tell(h, 'deploy', 'd42', deploy())
    await settle()
    await tell(h, 'deploy', 'd42', further, 2)
    expect(steps()).toEqual(['ok', 'ok', 'live'])
    now = { ...elsewhere, fix_deploys: [from(live)] }
    await tell(h, 'deploy', 'd42', live, 3)
    expect(text()).toContain('Fix #41 is live')
    await settle()
    expect(text()).toContain('Fix #41 is live')
    expect(text()).toContain('Production has it')
    await click(btn('Open #42'))
    expect(h.open.mock.lastCall?.[0]).toEqual({
      pageId: 'iii-cloud',
      context: { at: 'env', env: ENV, cloud_project: 'p-api', deployment: 42 },
    })
  })

  it('a page opened after it ended says how: live, or where it failed', async () => {
    await show([fix()], {}, { ...elsewhere, fix_deploys: [from(live)] })
    expect(text()).toContain('Fix #41 is live')
    const error = { stage: 'build', worker: 'api', code: 'BUILD_FAILED', hint: '', action: null }
    const failed = deploy({ status: 'failed', outcome: 'failed', error })
    await show([fix()], {}, { ...elsewhere, fix_deploys: [from(failed)] })
    expect(text()).toContain('#42 failed at Build · live')
    expect(btn('Open')).toBeTruthy()
  })

  it('the press is answered before its deployment is there: it is on its way all the same', async () => {
    let items = [item()]
    let now: Status = elsewhere
    const answers = {
      [LIST]: () => ({ items }),
      [GET]: { state: 'resolved', resolved_by: { origin: 'local' } },
      [RESPOND]: () => {
        items = []
        return { status: 'completed' }
      },
    }
    const h = await show([fix()], answers, () => now)
    await click(btn('Deploy the fix'))
    await settle()
    expect(btn('Deploying…')?.hasAttribute('disabled')).toBe(true)
    now = { ...elsewhere, running_deploys: [from(deploy())] }
    await tell(h, 'deploy', 'd42', deploy())
    await settle()
    expect(text()).toContain('Deploying #42')
  })

  it('a page opened while it is sent says so, and nothing is lost between the sending and the deployment', async () => {
    let now: Status = { ...elsewhere, sending_deploys: [{ environment_id: ENV, commit: ready.commit }] }
    const h = await show([fix()], {}, () => now)
    expect(text()).toContain('Deploying Fix #41')
    // The sending ends when the deployment is there: the status brings both.
    const said: string[] = []
    now = { ...elsewhere, running_deploys: [from(deploy())] }
    await tell(h, 'sending', ENV, { environment_id: ENV, commit: null })
    said.push(text())
    await settle()
    said.push(text())
    expect(said[0]).toMatch(/Deploying (Fix #41|#42)/)
    expect(said[1]).toContain('Deploying #42')
  })

  it('it stays while the agent answers what the person asks after it went live', async () => {
    const answers = fix({ handoff_id: 'h43', deployment_number: 43, state: 'working', commit: null, checked_at: null })
    const newer = deploy({ id: 'd44', number: 44, check_id: 'chk-43', status: 'ready', outcome: 'ready' })
    const now = { ...elsewhere, fix_deploys: [from(newer), from(live)] }
    await show([fix(), { ...answers, check_id: null, deployed: 'd44' }], {}, now)
    expect(text()).toContain('Fix #43 is live')
    expect(text()).toContain('Production has it')
    // The next one begins, and what is ready or live before it is still what there is to say.
    await show([fix(), { ...answers, check_id: null }], {}, now)
    expect(text()).toContain('The fix went live in #42 · #44 is live now')
  })

  it('of the fixes of the conversation, the one that is ready last is said', async () => {
    const next = fix({
      handoff_id: 'h42',
      deployment_number: 42,
      check_id: 'chk-42',
      commit: 'd'.repeat(40),
      checked_at: '2026-12-24T21:00:00Z',
    })
    const answers = { [LIST]: { items: [item({ title: 'Fix ready · 1 file' }, 'd'.repeat(40))] } }
    await show([fix(), next], answers, { ...elsewhere, fix_deploys: [from(live)] })
    expect(text()).toContain('Fix #42 ready · 1 file')
    expect(text()).not.toContain('is live')
  })
})

const changes: NonNullable<FixStatus['changes']> = [
  {
    what: 'Region name: the release check now uses centro_oeste',
    files: [{ file: 'release.py', added: 1, removed: 2 }],
    tested: 'no',
  },
  {
    what: 'Added a /health route',
    files: [{ file: 'workers/api/app.py', added: 4, removed: 0 }, { file: 'worker-compose.yaml' }],
    tested: 'said',
  },
  { files: [{ file: 'workers/api/requirements.txt', added: 3, removed: 0, is: 'new' }] },
]
const told = (over: Partial<FixStatus> = {}) =>
  fix({ changes, pull_url: 'https://github.com/ada/loja-api/pull/8', pull_request: 8, ...over })
const signs = () =>
  [...el.querySelectorAll('.iii-cloud-fx-signs > span')].map((s) => [
    s.textContent,
    s.querySelector('i')?.getAttribute('data-is'),
  ])

describe('a ready fix that says what it changed (D-330)', () => {
  const waits = { [LIST]: { items: [item()] }, [RESPOND]: { status: 'completed' } }
  it('has its main change whole, what is known of it apart from what is not, and its button', async () => {
    const h = await show([told()], waits)
    expect(el.querySelector('[role=status]')?.textContent).toBe('Fix #41 ready')
    expect(signs()).toEqual([
      ['Builds and starts on this machine', 'seen'],
      ["The fix itself wasn't tested", 'no'],
    ])
    expect(el.querySelector('.iii-cloud-fx-main > b')?.textContent).toBe(
      'Region name: the release check now uses centro_oeste',
    )
    expect(el.querySelector('.iii-cloud-fx-files')?.textContent).toBe('release.py +1 −2')
    expect(text()).not.toContain('Deploy it to')
    expect(btn('Deploy the fix')?.title).toBe('Merges PR #8 and puts it live')
    await click(btn('Deploy the fix'))
    expect(h.calls.find((c) => c.id === RESPOND)?.payload).toEqual({
      item_id: 'control-plane:fix:1',
      action_id: 'deploy',
    })
  })
  it('says that it builds and starts by the name of the machine', async () => {
    await show([told()], { ...waits, 'control-plane::federation::get': { machine_name: 'Máquina A' } })
    expect(signs()[0]).toEqual(['Builds and starts on Máquina A', 'seen'])
  })
  it('speaks of the main change where another one comes first, which the closed card shows', async () => {
    const two = [
      { what: 'Newer', files: [], tested: 'no' },
      { what: 'Main', files: [], tested: 'said', main: true },
    ]
    await show([told({ changes: two })], waits)
    expect(signs()[1]).toEqual(['Its agent says it tested the fix', 'said'])
    expect(el.querySelectorAll('.iii-cloud-fx-tile path')[1]?.getAttribute('data-is')).toBe('said')
    expect(el.querySelector('.iii-cloud-fx-main > b')?.textContent).toBe('Newer')
  })
  it('opens the other changes right there, and folds them', async () => {
    await show([told({ more_files: 1 })], waits)
    await click(btn('2 more changes'))
    expect([...el.querySelectorAll('.iii-cloud-fx-card li')].map((l) => l.textContent)).toEqual([
      'Region name: the release check now uses centro_oesterelease.py +1 −2Not tested',
      'Added a /health routeworkers/api/app.py +4 −0worker-compose.yaml Its agent says it tested this',
      'Also changes, with no word of the agentworkers/api/requirements.txt +3 −0 new?Not known if it was tested',
      '1 more file',
    ])
    expect(el.querySelector<HTMLAnchorElement>('.iii-cloud-fx-see')?.href).toBe(
      'https://github.com/ada/loja-api/pull/8/files',
    )
    expect(document.activeElement).toBe(btn('Fold'))
    await click(btn('Fold'))
    expect(document.activeElement).toBe(btn('2 more changes'))
  })
  it('keeps why the last try was refused', async () => {
    const refused = item({
      description: 'The pull request has conflicts.',
      actions: [{ id: 'check_again', label: 'Ask to check it again' }],
    })
    await show([told()], { [LIST]: { items: [refused] } })
    expect(text()).toContain('The pull request has conflicts.')
    expect(btn('Ask to check it again')).toBeTruthy()
  })
  it('is as before without its changes, and for commits of the person', async () => {
    for (const other of [told({ changes: undefined }), told({ about: 'unpublished' })]) {
      await show([other], waits)
      expect(el.querySelector('.iii-cloud-fx')).toBeNull()
      expect(text()).toContain('Checked on this machine. Deploy it to')
    }
  })
})

describe('a ready fix whose agent the person wrote to (D-331)', () => {
  const waits = { [LIST]: { items: [item()] } }
  const on = (over: Partial<FixStatus> = {}) => told({ state: 'working', on_message: true, commit: null, ...over })
  const hears = (h: ReturnType<typeof fakeHost>, what: 'said' | 'turn', e: object) =>
    act(async () => [...h.handlers].find(([id]) => id.includes(`-${what}::`))?.[1]({ session_id: CHAT, ...e }))
  /** The worker says that its fixes changed. */
  const reads = async (h: ReturnType<typeof fakeHost>) => {
    await act(async () => [...h.handlers].find(([id]) => id.includes('-line-'))?.[1]({}))
    await settle()
  }
  it('has what was ready under the arrow and nothing to press, in its chat and where it was asked for', async () => {
    for (const other of [on(), on({ session_id: 'another', asked_in: [CHAT] })]) {
      await show([other])
      expect(el.querySelector('[role=status]')?.textContent).toBe('Its agent is on your message')
      expect(el.querySelector('.iii-cloud-fx-card')?.textContent).toBe('What was ready3 changes')
      expect(text()).not.toContain('Deploy')
      await click(btn('3 changes'))
      expect(el.querySelectorAll('.iii-cloud-fx-card li')).toHaveLength(3)
      await act(async () => root.render(null))
    }
  })
  it('loses its button at the message, before the machine reads it, and has it back with what changed', async () => {
    let fixes = [told()]
    const h = await show([], { ...waits, 'iii-cloud::project::status': () => ({ fixes }) })
    expect(btn('Deploy the fix')).toBeTruthy()
    await hears(h, 'said', {})
    expect(text()).toContain('Its agent is on your message')
    expect(btn('Deploy the fix')).toBeFalsy()
    fixes = [on()]
    await reads(h)
    expect(text()).toContain('Its agent is on your message')
    fixes = [told({ after_message: 'changed', changes: [{ ...changes[0], after_message: true }, ...changes.slice(1)] })]
    await reads(h)
    expect(el.querySelector('.iii-cloud-fx-seal')?.textContent).toBe('Changed after your message')
    expect(btn('Deploy the fix')).toBeTruthy()
  })
  it('has it back too when the turn ends and the machine had nothing to say of the message', async () => {
    const h = await show([], { ...waits, 'iii-cloud::project::status': () => ({ fixes: [told()] }) })
    await hears(h, 'said', {})
    expect(btn('Deploy the fix')).toBeFalsy()
    await hears(h, 'turn', { status: 'done' })
    await settle()
    expect(btn('Deploy the fix')).toBeTruthy()
  })
  it('says what was taken out, or that it is the same', async () => {
    await show(
      [told({ after_message: 'changed', taken_out: [{ what: 'The old name', files: [{ file: 'a.py' }] }] })],
      waits,
    )
    await click(btn('2 more changes'))
    expect([...el.querySelectorAll('.iii-cloud-fx-card li')].at(-1)?.textContent).toBe(
      'Taken out after your messageThe old namea.py ',
    )
    await act(async () => root.render(null))
    await show([told({ after_message: 'same' })], waits)
    expect(el.querySelector('.iii-cloud-fx-seal')?.textContent).toBe('Same as before your message')
  })
  it('pressed before the message, goes on its way', async () => {
    await show([told({ on_message: true })], {}, { ...quiet, sending: ready.commit })
    expect(text()).toContain('Deploying Fix #41')
    expect(text()).not.toContain('Its agent is on your message')
  })
})

describe('the fix of a conversation, pressed on another screen', () => {
  const pressed = async (closed: unknown) => {
    let items = [item()]
    const h = await show([fix()], { [LIST]: () => ({ items }), [GET]: closed })
    expect(btn('Deploy the fix')).toBeTruthy()
    items = []
    await itemsMoved(h)
    await settle()
    return h
  }

  it('is on its way from the press on, before anything is sent', async () => {
    const h = await pressed({ state: 'resolved', resolved_by: { origin: 'cloud', actor: { type: 'user' } } })
    expect(btn('Deploying…')?.hasAttribute('disabled')).toBe(true)
    expect(h.calls.filter((c) => c.id === GET).map((c) => c.payload)).toEqual([{ item_id: 'control-plane:fix:1' }])
  })

  it('closed by anything but its deploy, it does not say that it goes', async () => {
    for (const closed of [
      { state: 'dismissed', resolved_by: { origin: 'cloud' } },
      { state: 'resolved', resolved_by: { origin: 'cloud', reason: 'check_again' } },
      { state: 'resolved', resolved_by: { type: 'system', reason: 'no_longer_waits' } },
      new Error('no such function'),
    ]) {
      await pressed(closed)
      expect(el.textContent).toBe('')
    }
  })
})

describe('the fix of a conversation', () => {
  it('is ready: the button of Needs you is here, one press, and its way up is followed to the end', async () => {
    let items = [item()]
    let now = quiet
    const h = await show([fix()], { [LIST]: () => ({ items }), [RESPOND]: () => ({ status: 'completed' }) }, () => now)
    expect(text()).toContain('Fix #41 ready · 2 files')
    expect(text()).toContain('Deploy it to get your change live in production.')
    items = []
    now = { ...quiet, deploys: [deploy()] }
    await click(btn('Deploy the fix'))
    await settle()
    expect(h.calls.filter((c) => c.id === RESPOND).map((c) => c.payload)).toEqual([
      { item_id: 'control-plane:fix:1', action_id: 'deploy' },
    ])
    expect(el.querySelector('[role=dialog]')).toBeNull()
    expect(btn('Deploy the fix')).toBeNull()
    expect(text()).toContain('Deploying #42')
    expect(text()).toContain('Build')
    expect(steps()).toEqual(['ok', 'live', 'edge'])
    const tell = (record: Deploy) =>
      act(async () =>
        h.handlers.get(`${EVENTS_FN}::console-test`)?.({ kind: 'deploy', id: record.id, record, rev: record.number }),
      )
    now = { ...quiet, deploys: [deploy({ status: 'ready', outcome: 'ready' })] }
    await tell(now.deploys[0])
    await settle()
    expect(text()).toContain('Fix #41 is live')
    expect(text()).toContain('Production has it')
    expect(btn('Open #42')).toBeTruthy()
  })

  it('what fixes nothing is said by what goes live: the commits of the person, or the work alone (D-237)', async () => {
    const work = (takes?: number) => fix({ deployment_id: null, deployment_number: null, about: 'unpublished', takes })
    const up = { ...quiet, deploys: [deploy({ status: 'ready', outcome: 'ready' })] }
    for (const [one, says] of [
      [work(1), 'Your commits are live'],
      [work(), 'It is live'],
    ] as const) {
      await show([one], {}, up)
      expect(el.querySelector('.iii-cloud-fixbar b')?.textContent).toBe(says)
      expect(text()).not.toContain('fix')
    }
  })

  it('pressed: until the deployment is there it is on its way, and is not offered again', async () => {
    let answered = (_: unknown) => {}
    await show([fix()], { [LIST]: { items: [item()] }, [RESPOND]: () => new Promise((r) => (answered = r)) })
    await click(btn('Deploy the fix'))
    expect(btn('Deploying…')?.hasAttribute('disabled')).toBe(true)
    await act(async () => answered({ status: 'refused', message: 'main changed since the check.' }))
    await settle()
    expect(text()).toContain('main changed since the check.')
  })

  it('stopped on its way: which step, and the way to it', async () => {
    const error = { stage: 'build', worker: 'api', code: 'BUILD_FAILED', hint: '', action: null }
    const h = await show([fix()], {}, { ...quiet, deploys: [deploy({ status: 'failed', outcome: 'failed', error })] })
    expect(text()).toContain('#42 failed at Build')
    await click(btn('Open'))
    expect(h.open.mock.lastCall?.[0]).toMatchObject({
      pageId: 'iii-cloud',
      context: { at: 'env', env: ENV, deploy: 'd42' },
    })
  })

  it('goes live with another one: its button is here too', async () => {
    const other = fix({ handoff_id: 'h43', session_id: 'chat-43', deployment_number: 43, commit: 'c'.repeat(40) })
    const both = item({ actions: [{ id: 'deploy', label: 'Deploy both fixes' }] }, 'c'.repeat(40))
    await show([fix({ goes_with: 'h43' }), other], { [LIST]: { items: [both] } })
    expect(text()).toContain('Fix #43 ready')
    expect(text()).toContain('With Fix #41.')
    expect(btn('Deploy both fixes')).toBeTruthy()
  })

  it('"Do it for me": its button goes to the review, as in Needs you, and answers nothing', async () => {
    const review = item({
      title: 'Ready to deploy',
      actions: [
        {
          id: 'review',
          label: 'Review and deploy',
          open: { page_id: 'iii-cloud', context: { at: 'deploy', env: ENV } },
        },
      ],
    })
    const h = await show([fix({ deployment_id: null, deployment_number: null })], { [LIST]: { items: [review] } })
    await click(btn('Review and deploy'))
    expect(h.open.mock.lastCall?.[0]).toEqual({ pageId: 'iii-cloud', context: { at: 'deploy', env: ENV } })
    expect(h.calls.some((c) => c.id === RESPOND)).toBe(false)
  })

  it('is there wherever the console has the slot, and an older console goes without it', async () => {
    const { host } = fakeHost(quiet)
    const slot = vi.fn()
    setup({ ...host, chat: { ...host.chat, registerTurnSummary: slot } } as unknown as Host)
    expect(slot.mock.lastCall?.[0].id).toBe('iii-cloud-fix')
    expect(() => setup(host)).not.toThrow()
  })

  describe('asked for here, at work in a conversation of its own (D-301)', () => {
    const asked = (over: Partial<FixStatus> = {}) =>
      fix({
        session_id: 'chat-work',
        asked_in: [CHAT],
        deployment_id: null,
        deployment_number: null,
        about: 'unpublished',
        takes: 1,
        ...over,
      })
    const at = (state: FixStatus['state'], over: Partial<FixStatus> = {}) =>
      asked({ state, commit: null, check_id: null, checked_at: null, ...over })
    const bar = () => [...el.querySelectorAll('.iii-cloud-fixbar-text > :is(b, span)')].map((e) => e.textContent)

    it('is followed here from the start, each time with the way to its conversation', async () => {
      const up = { ...quiet, deploys: [deploy()] }
      const down = { ...quiet, deploys: [deploy({ status: 'ready', outcome: 'ready' })] }
      const items = { [LIST]: { items: [item({ title: 'Ready to deploy · Explain the swaps' })] } }
      for (const [one, status, answers, title, detail, buttons] of [
        [at('working'), quiet, {}, 'An agent is on it', 'You press Deploy when it is ready.', ['Open chat']],
        [at('asking'), quiet, {}, 'Your commits wait for you', 'Its agent asks you', ['Answer']],
        [asked(), quiet, items, 'Ready to deploy · Explain the swaps', '', ['Deploy the fix', 'Open chat']],
        [asked(), up, {}, 'Deploying #42 · production', '', ['Open', 'Open chat']],
        [asked(), down, {}, 'Your commits are live', '', ['Open #42', 'Open chat']],
        [at('failed', { why: 'nothing_changed' }), quiet, {}, "The agent couldn't get them ready", '', ['Open chat']],
        [
          at('working', { about: 'd41', deployment_number: 41 }),
          quiet,
          {},
          'An agent is on it',
          'You press Deploy the fix when it is ready.',
          ['Open chat'],
        ],
        [at('asking', { about: 'd41' }), quiet, {}, 'The fix waits for you', '', ['Answer']],
      ] as const) {
        await show([one], answers, status, { openConversation: vi.fn() })
        expect(bar()[0], title).toBe(title)
        if (detail) expect(bar().at(-1), title).toBe(detail)
        expect(
          [...el.querySelectorAll('button')].map((b) => b.textContent),
          title,
        ).toEqual(buttons)
      }
    })

    it('says what its agent asks, in the words iii cloud has (D-323)', async () => {
      const words =
        "Send your commit “Conta como trocar um produto” and the agent's changes to GitHub and open their pull request"
      const activity_id = 'default:harness:agent.session:chat-work'
      const push = { id: 'push', kind: 'approval', activity_id, description: null, actions: [], created_at: 2 }
      const asks = { ...push, id: 'q', kind: 'question', description: '2 questions: Dados, Frequência' }
      const detail = () => bar().at(-1)
      let items: object[] = [
        { ...push, call: { words } },
        { ...push, id: 'other', activity_id: 'default:harness:agent.session:another', created_at: 9 },
      ]
      const h = await show([at('asking')], { [LIST]: () => ({ items }) })
      expect(bar()).toEqual(['Your commits wait for you', `${words}?`])
      // It asks something else: the line follows Needs you.
      items = [asks]
      await itemsMoved(h)
      await settle()
      expect(detail()).toBe('2 questions: Dados, Frequência')
      // A call the machine has no words for, and nothing known of it yet.
      items = [{ ...push, call: { words: null, function_id: 'shell::run' } }]
      await itemsMoved(h)
      await settle()
      expect(detail()).toBe('Call shell::run?')
      items = []
      await itemsMoved(h)
      await settle()
      expect(detail()).toBe('Its agent asks you')
    })

    it('what its agent asks is answered in its conversation', async () => {
      const openConversation = vi.fn()
      await show([at('asking')], {}, quiet, { openConversation })
      await click(btn('Answer'))
      expect(openConversation).toHaveBeenCalledExactlyOnceWith('chat-work')
    })

    it('comes after the work of the conversation itself, and shows when there is nothing to say of that one', async () => {
      const openConversation = vi.fn()
      const other = at('working', { handoff_id: 'h50' })
      await show([fix(), other], { [LIST]: { items: [item()] } }, quiet, { openConversation })
      expect(bar()[0]).toBe('Fix #41 ready · 2 files')
      expect(btn('Open chat')).toBeNull()
      // It went live long ago: the list keeps it as ready.
      await show([fix(), other], {}, quiet, { openConversation })
      expect(bar()[0]).toBe('An agent is on it')
    })

    it('of several, the newest asked that is not over is said', async () => {
      const over = asked({ handoff_id: 'h52', deployed: 'd42' })
      const live = { ...quiet, deploys: [deploy({ status: 'ready', outcome: 'ready' })] }
      const asks = at('asking', { handoff_id: 'h50' })
      const works = at('working', { handoff_id: 'h51' })
      await show([asks, works, over], {}, live)
      expect(bar()[0]).toBe('An agent is on it')
      await show([over], {}, live)
      expect(bar()[0]).toBe('Your commits are live')
    })

    it('waits its turn with no conversation yet: the one it has is of the agent before it', async () => {
      const waits = { handoff_id: 'h41', position: 1, asks: false }
      await show([at('starting', { session_id: CHAT, waits_for: waits })], {}, quiet, { openConversation: vi.fn() })
      expect(bar()).toEqual(['Your commits', 'Next in line'])
      expect(el.querySelector('button')).toBeNull()
    })

    it('stopped, or of an older worker, says nothing', async () => {
      await show([at('stopped')])
      expect(el.textContent).toBe('')
      await show([at('asking', { asked_in: undefined })])
      expect(el.textContent).toBe('')
    })
  })

  describe('something newer is live since (D-317)', () => {
    const passed = [stage('build', 'passed'), stage('release', 'skipped')]
    const listed = (number: number, over: object = {}) => ({ id: `d${number}`, number, status: 'ready', ...over })
    const now5 = listed(45, { current: true })
    const cloud =
      (...deployments: object[]) =>
      ({ path }: Record<string, unknown>) =>
        String(path).endsWith('/deployments')
          ? { status: 200, body: { deployments } }
          : { status: 200, body: listed(42, { stages: passed }) }
    const out = { deployment_id: 'd42', number: 42, environment_id: ENV, fix: false }
    const before = (over: object = {}) => ({ [DETAIL]: { activity: { went_out: { ...out, ...over } } } })
    const bar = () => el.querySelector('.iii-cloud-fixbar')
    const title = () => el.querySelector('.iii-cloud-fixbar b')?.textContent

    it('its work still in the list says in which one it went live, in the neutral tone, with the way to it', async () => {
      const both = { ...quiet, deploys: [{ ...live, id: 'd45', number: 45, check_id: 'other' }, live] }
      const h = await show([fix({ about: 'unpublished', takes: 1 })], {}, both)
      expect(title()).toBe('Your commits went live in #42 · #45 is live now')
      expect(bar()?.getAttribute('data-mark')).toBe('note')
      await click(btn('Open #42'))
      expect(h.open.mock.lastCall?.[0]).toEqual({
        pageId: 'iii-cloud',
        context: { at: 'env', env: ENV, deploy: 'd42' },
      })
      await show([fix()], {}, both)
      expect(title()).toBe('The fix went live in #42 · #45 is live now')
    })

    it('once the machine has another work in hand, the conversation still says it, as iii cloud knows it', async () => {
      const h = await show([], { ...before(), 'iii-cloud::api': cloud(now5, listed(42)) })
      expect(title()).toBe('Your commits went live in #42 · #45 is live now')
      expect(btn('Open #42')).toBeTruthy()
      expect(h.calls.find((c) => c.id === DETAIL)?.payload).toEqual({ activity_id: CHAT })
      // Older than the ones the list has: it is read by itself.
      await show([], { ...before({ fix: true }), 'iii-cloud::api': cloud(now5) })
      expect(title()).toBe('The fix went live in #42 · #45 is live now')
      // Nothing newer went live.
      await show([], { ...before(), 'iii-cloud::api': cloud(listed(42, { current: true })) })
      expect(title()).toBe('Your commits are live')
    })

    it('what was never live says nothing: it failed, was canceled, or another one came before it ran', async () => {
      const pending = [stage('build', 'passed'), stage('release', 'pending')]
      for (const [over, says] of [
        [{ status: 'replaced', stages: passed }, 'Your commits went live in #42 · #45 is live now'],
        [{ status: 'replaced', stages: pending }, undefined],
        [{ status: 'replaced', stages: [] }, undefined],
        [{ status: 'failed', stages: passed }, undefined],
        [{ status: 'canceled', stages: [] }, undefined],
      ] as const) {
        await show([], { ...before(), 'iii-cloud::api': cloud(now5, listed(42, over)) })
        expect(title(), JSON.stringify(over)).toBe(says)
      }
      const taken = deploy({ status: 'replaced', outcome: 'replaced', stages: pending })
      await show([fix()], { 'iii-cloud::api': cloud(now5, listed(42, taken)) }, { ...quiet, deploys: [taken] })
      expect(el.textContent).toBe('')
    })

    it('newer work of the conversation is what there is to say', async () => {
      const both = { ...quiet, deploys: [{ ...live, id: 'd45', number: 45, check_id: 'other' }, live] }
      const next = fix({ handoff_id: 'h50', session_id: 'work', asked_in: [CHAT], state: 'working', commit: null })
      await show([fix(), { ...next, check_id: null }], {}, both)
      expect(title()).toBe('An agent is on it')
    })
  })

  it('says nothing in a conversation without a fix, nor while it is at work, nor of another one', async () => {
    const h = await show([fix({ session_id: 'other' })], { [LIST]: { items: [item()] } })
    expect(el.textContent).toBe('')
    // Nor does it read what it has no use for.
    expect(new Set(h.calls.map((c) => c.id))).toEqual(new Set(['iii-cloud::project::status', DETAIL]))
    await show([fix({ state: 'working', commit: null })], { [LIST]: { items: [item()] } })
    expect(el.textContent).toBe('')
  })
})

describe('live, by the environment it is live in (D-346)', () => {
  const TEST = 'env-test'
  const SHA = ready.commit
  const inTest = (over: Partial<Status> = {}, role = 'Developer'): Status => ({
    ...quiet,
    connection: { ...base.connection, teams: [{ ...base.connection.teams[0], id: TEAM, role }] },
    project: {
      ...base.project!,
      environments: [{ ...base.project!.environments[0], id: TEST, name: 'test', production: false }],
    },
    deploys: [deploy({ environment_id: TEST, status: 'ready', outcome: 'ready' })],
    ...over,
  })
  const test = { id: TEST, name: 'test', production: false, url: 'https://loja-test.iii.cloud' }
  const production = (current: object | null) => ({ id: 'env-prod', name: 'live', production: true, current })
  const serves = (made: object | null, sha = '9'.repeat(40)) => production({ id: 'd12', number: 12, sha, made })
  const at = async (fixed: Partial<FixStatus>, environments: object[], status = inTest()) => {
    const fixes = [fix({ environment_id: TEST, ...fixed })]
    return show([], { 'iii-cloud::project::status': { fixes, ...linked(...environments) } }, status)
  }
  const commits = { about: 'unpublished', takes: 1 } as const
  const bar = () => [
    el.querySelector('.iii-cloud-fixbar b')?.textContent,
    el.querySelector('.iii-cloud-fixbar-text > span')?.textContent,
    ...[...el.querySelectorAll('.iii-cloud-fixbar button, .iii-cloud-fixbar a')].map((b) => b.textContent),
  ]
  const VISIT = 'Visit test (opens in a new tab)'

  it('in test, says that production does not have it, and its button only opens the way there', async () => {
    for (const [work, title] of [
      [{}, 'The fix is live in test'],
      [commits, 'Live in test'],
    ] as const) {
      const h = await at(work, [test, serves({ live: [], not_live: [SHA] })])
      expect(bar()).toEqual([title, "Production doesn't have it yet", VISIT, 'Take it to production'])
      const button = btn('Take it to production')
      const said = document.getElementById(button?.getAttribute('aria-describedby') ?? '')
      expect(said?.textContent).toBe('Shows the way to production. Nothing changes until you press Deploy.')
      h.calls.length = 0
      await click(button)
      expect(h.open.mock.calls).toEqual([[{ pageId: 'iii-cloud', context: { at: 'env', env: 'env-prod' } }]])
      expect(h.calls).toEqual([])
      await act(async () => root.render(null))
    }
    // Nothing is live in production.
    await at({}, [test, production(null)])
    expect(bar()[1]).toBe("Production doesn't have it yet")
  })

  it('with no production, opens the creation of one', async () => {
    const h = await at(commits, [test], inTest({}, 'Admin'))
    expect(bar()).toEqual(['Live in test', 'There is no production yet', VISIT, 'Set up production'])
    await click(btn('Set up production'))
    expect(h.open.mock.calls).toEqual([
      [{ pageId: 'iii-cloud', context: { at: 'env', env: TEST, newEnv: 'production' } }],
    ])
  })

  it('hears of a production made from iii cloud when the person comes back to it (D-368)', async () => {
    const environments: object[] = [test]
    const read = () => ({ fixes: [fix({ environment_id: TEST, ...commits })], ...linked(...environments) })
    await show([], { 'iii-cloud::project::status': read }, inTest({}, 'Admin'))
    expect(bar()[1]).toBe('There is no production yet')
    environments.push(production(null))
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'))
    })
    await flush()
    expect(bar()).toEqual(['Live in test', "Production doesn't have it yet", VISIT, 'Take it to production'])
  })

  it('shows only the words to who may not do it', async () => {
    await at({}, [test, production(null)], inTest({}, 'Viewer'))
    expect(bar()).toEqual(['The fix is live in test', "Production doesn't have it yet", VISIT])
    // A Developer deploys to production, and makes no environment.
    await at({}, [test], inTest({}, 'Developer'))
    expect(bar()).toEqual(['The fix is live in test', 'There is no production yet', VISIT])
  })

  it('once production has it too, by its commit or by the squash of it, says it as of production', async () => {
    for (const has of [serves(null, SHA), serves({ live: [SHA], not_live: [] })]) {
      const h = await at({}, [test, has])
      expect(bar()).toEqual(['Fix #41 is live', 'Production has it', 'Open #12'])
      await click(btn('Open #12'))
      expect(h.open.mock.lastCall?.[0]).toEqual({
        pageId: 'iii-cloud',
        context: { at: 'env', env: 'env-prod', deploy: 'd12' },
      })
      // What went live is one press away to see (production says where it answers).
      await at({}, [test, { ...has, url: 'https://loja.iii.cloud' }])
      expect(bar().slice(2)).toEqual(['Visit (opens in a new tab)', 'Open #12'])
      expect(el.querySelector<HTMLAnchorElement>('.iii-cloud-fixbar a')?.href).toBe('https://loja.iii.cloud/')
      await act(async () => root.render(null))
    }
  })

  it('says nothing of production when the machine does not know, and never that test is production', async () => {
    await at({}, [test, serves({ live: [], not_live: [] })])
    expect(bar()).toEqual(['The fix is live in test', 'In #42', VISIT])
    await act(async () => root.render(null))
    await at({}, [])
    expect(bar()).toEqual(['The fix is live in test', 'In #42', 'Open'])
    await act(async () => root.render(null))
    // Something newer is live there.
    const newer = deploy({
      id: 'd45',
      number: 45,
      environment_id: TEST,
      check_id: 'other',
      status: 'ready',
      outcome: 'ready',
    })
    const one = inTest()
    await at({}, [test, production(null)], { ...one, deploys: [newer, ...one.deploys] })
    expect(bar()[0]).toBe('The fix went live in test #42 · #45 is live now')
  })
})
