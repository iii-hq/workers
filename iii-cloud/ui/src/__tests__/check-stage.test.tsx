// The check on the Deploy screen (CheckStage): its header says the next thing to do with the lists' own numbers; You
// has the action in each item (a secret's field, a decision's two ways, the check's words for the rest); Your agent
// starts by itself and keeps Stop on screen; Details is one closed fold; Ready says what the deploy does.
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it, type Mock, vi } from 'vitest'
import { LaunchNote } from '../AgentRow'
import { setLaunch } from '../asked'
import { CheckStage, deployLockReason, retryPayload } from '../CheckStage'
import { findings } from '../findings'
import { boards } from '../fixtures'
import { agent, apiPath, base, deployFixer, failedDeploy, planHeld31, pr, problems, ready } from '../fixtures/base'
import { found, passed, rcFixing, rcFixingHere, rcVariables, rights } from '../fixtures/check'
import { DEV, live6, serving5 } from '../fixtures/deploy'
import { rcValues, valueItem } from '../fixtures/values'
import { handOff } from '../handoff'
import { hubOf, useStatus } from '../hub'
import { WithMiniChat } from '../MiniChat'
import { agentAsks, checklist, EVENTS_FN, handoffMessage, notConnected, openProblems, runTail, wayOf } from '../model'
import { secretLike, waitingElsewhere } from '../parts'
import type { Route } from '../route'
import type { ChangeEvent, Deploy, Status, WorkerError } from '../types'
import { copyFlash } from './hooks-mock'
import { fakeHost } from './host'
import {
  btn,
  byText,
  click,
  cloudAnswers,
  el,
  flush,
  lastCall,
  PRESS,
  PRESS_PUBLISH,
  root,
  TO_AUTO,
  text,
  type,
  usePage,
  withAuto,
  withProduction,
  withUnsentAuto,
} from './util'

usePage()

/** The stage as the area mounts it, on the hub's live status, with the launch note CloudPage shows above it. */
function Live({
  narrow = false,
  ...props
}: {
  host: Host
  go: (r: Route) => void
  narrow?: boolean
  onChange?: (trigger: HTMLElement) => void
}) {
  const { status } = useStatus(props.host, { refresh: false })
  return status ? (
    <WithMiniChat
      host={props.host}
      status={status}
      go={props.go}
      route={{ at: 'deploy', env: status.project?.environment?.id ?? '' }}
    >
      <LaunchNote host={props.host} check={status.check?.id} />
      <CheckStage {...props} status={status} narrow={narrow} />
    </WithMiniChat>
  ) : null
}

type Opts = { openScreen?: Mock; narrow?: boolean }
let mounts = 0
async function stage(
  status: Parameters<typeof fakeHost>[0],
  answers: Parameters<typeof fakeHost>[1] = {},
  opts: Opts = {},
) {
  const h = fakeHost(status, answers)
  const host = h.host as unknown as { panels: Record<string, unknown> }
  if (opts.openScreen) host.panels.openScreen = opts.openScreen
  const go = vi.fn()
  mounts += 1
  await act(async () => root.render(<Live key={mounts} host={h.host} go={go} narrow={opts.narrow} />))
  await flush()
  return { ...h, go }
}

/** A stage whose status can change under it: `show` reads the new one, as the worker's next status would be. */
async function stageLive(status: Status, answers: Parameters<typeof fakeHost>[1] = {}) {
  let cur = status
  const h = await stage(() => cur, answers)
  return {
    ...h,
    show: (next: Status) => {
      cur = next
      return act(async () => hubOf(h.host).refresh(true))
    },
  }
}

const B = (id: keyof typeof boards) => boards[id].status
const PASSED = /^9c04e7f passed at \d\d:\d\d, here, the way iii cloud will run it$/
const title = () => el.querySelector('.iii-cloud-cs-verdict > span')?.textContent
/** A link's words without the hidden new-tab hint. */
const linkText = (a: Element) => a.textContent?.replace(' (opens in a new tab)', '')
const region = (name: string) => el.querySelector(`[role=region][aria-label="${name}"], section[aria-label="${name}"]`)
const fire = (h: ReturnType<typeof fakeHost>, ev: ChangeEvent) =>
  act(async () => h.handlers.get('iii::iii-cloud-ui::events::console-test')?.(ev))
const handoffs = (h: { calls: { id: string }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::handoff') as unknown as { id: string; payload: Record<string, unknown> }[]
const marker = { 'iii-cloud::handoff': { id: 'ho-9', marker: '[iii-cloud handoff ho-9]' } }
const deployButton = () =>
  [...el.querySelectorAll('button:not(.iii-cloud-pipe-step)')].find((b) =>
    /^(Deploy to \w+|Merge and deploy to \w+|Deploy again)/.test(b.textContent ?? ''),
  )
/** Every deploy goes through its confirmation: press it (the typed name is for production and unchecked deploys). */
const confirmDeploy = (label = 'Deploy') =>
  click([...el.querySelectorAll('[role=dialog] button')].find((b) => b.textContent === label))
/** Presses the screen's deploy button and reads the confirmation that opens (its rows come from iii cloud's list too). */
const confirmation = async () => {
  await click(deployButton())
  await flush()
  return el.querySelector('[role=dialog]')
}
/** The rows of "What the check found", the detail pane, and the pipeline's stage cards. */
const foundRows = () => [...el.querySelectorAll('button.iii-cloud-cs-found')]
const whereOf = (r: Element) => r.querySelector('.iii-cloud-cs-fwhere')?.textContent ?? ''
/** The rows that are problems (not the warnings and notes). */
const problemRows = () => foundRows().filter((r) => r.hasAttribute('data-owner'))
const youItems = () => foundRows().filter((r) => r.getAttribute('data-owner') === 'you')
const agentLines = () => foundRows().filter((r) => r.getAttribute('data-owner') === 'agent')
const pane = () => el.querySelector('#iii-cloud-cs-detail')
/** A row opens its peek in place; the first one is open already, and pressing an open row closes it. */
const openRow = async (r: Element | null | undefined) => {
  if (r?.getAttribute('aria-expanded') !== 'true') await click(r)
}
const stageCard = (name: string) =>
  [...el.querySelectorAll('button.iii-cloud-pipe-step')].find((b) => b.textContent?.includes(name))
/** The list and the detail of the one in evidence: where a problem's words are. */
const problemsText = () => (region('What the check found')?.textContent ?? '') + (pane()?.textContent ?? '')
/** The check's two parts: the stage cards and what was found. */
const pipe = () => el.querySelector('.iii-cloud-cs')
const lineOf = (name: string) => stageCard(name) as HTMLElement
const openStage = (name: string) => click(stageCard(name))
const countOf = (name: string) => region(name)?.querySelector('.iii-cloud-count, .cl-count')?.textContent

/** The row's own button asks for that one problem; any other would be a second way to the agent. */
const fixButtonsOutsideRow = () =>
  [...document.querySelectorAll('button')].filter(
    (b) => b.textContent === 'Fix with your agent' && !b.closest('.iii-cloud-cs-fixask'),
  ).length

/** iii cloud's list of an environment, with `d` as the one that serves it. */
const servedBy = (d: Status['deploys'][number]) =>
  cloudAnswers({
    [apiPath('/deployments', d.environment_id)]: {
      deployments: [
        {
          id: d.id,
          number: d.number,
          environment_id: d.environment_id,
          type: 'push',
          status: 'ready',
          current: true,
          commit: { sha: d.commit.sha },
          triggered_by: { user_id: null, api_key_id: null },
          created_at: d.created_at,
          finished_at: null,
        },
      ],
    },
  })

describe('opening the screen', () => {
  it('"never deployed" only for an environment with no ready deployment; unknown is not never', async () => {
    const s = B('deploy-checking')
    const none = {
      ...s,
      check: null,
      checks: [],
      deploys: [],
      project: { ...s.project!, checkout: { ...s.project!.checkout, not_served: null } },
    }
    await stage(none)
    expect(text()).toContain('dev was never deployed')
    const served = {
      ...none,
      deploys: [{ ...failedDeploy, environment_id: s.project!.environment!.id, outcome: 'ready' as const }],
    }
    await stage(served as unknown as Status)
    expect(text()).not.toContain('never deployed')
  })

  it('"Do it for me" is in the head with no check; an agent at work hides it', async () => {
    await stage({ ...B('deploy-checking'), check: null, checks: [] })
    expect(btn('Do it for me')).toBeTruthy()
    await stage({ ...B('deploy-fixing'), check: null, checks: [] })
    expect(btn('Do it for me')).toBeNull()
  })

  it('with no check it starts nothing: the header line, what goes, Check; Check starts the check', async () => {
    const h = await stage({ ...B('deploy-checking'), check: null, checks: [] })
    expect(title()).toBe('Check billing for dev')
    expect(text()).toContain("billing: 2 commits dev doesn't have, to dev")
    expect(text()).toContain('api/worker-compose-prod.yaml')
    expect(deployButton()?.hasAttribute('disabled')).toBe(true)
    // The grey Deploy says under itself when it unlocks.
    expect(el.querySelector('.iii-cloud-cs-reason')?.textContent).toBe('Unlocks when a check passes')
    expect(h.calls.filter((c) => c.id !== 'iii-cloud::status')).toEqual([])
    await click(btn('Check'))
    expect(lastCall(h.calls)).toEqual({
      id: 'iii-cloud::check',
      payload: {
        expected_environment_id: B('deploy-checking').project!.environment!.id,
        run: true,
        from_page: true,
        manifest: 'api/worker-compose-prod.yaml',
      },
    })
  })
})

describe('the title counts the problems, and the list holds them', () => {
  const statuses: [string, Status][] = [
    ['problems', B('deploy-problems')],
    ['fixing', B('deploy-fixing')],
    ['decision', B('deploy-decision')],
    ['an open problem', B('deploy-open-problem')],
    ['release-control test', rcFixing],
  ]
  it.each(
    statuses,
  )('%s: N problems before dev, as many rows as the list holds, yours first, each with who fixes it', async (_name, status) => {
    await stage(status)
    // More than five problems: the group shows five, and "Show more" holds the rest.
    const more = [...el.querySelectorAll('button')].find((b) => /^Show \d+ more problems?$/.test(b.textContent ?? ''))
    if (more) await click(more)
    const t = title() ?? ''
    const rows = problemRows()
    const n = Number(/^(\d+) problems? before/.exec(t)?.[1] ?? 0)
    expect(n).toBe(rows.length)
    expect(countOf('What the check found') ?? '0').toBe(String(foundRows().length))
    expect(rows.filter((r) => r.getAttribute('data-owner') === 'you')).toHaveLength(youItems().length)
    expect(rows.filter((r) => r.getAttribute('data-owner') === 'agent')).toHaveLength(agentLines().length)
    // Yours come first, and every row says where it is (its file and line, else its stage).
    const owners = rows.map((r) => r.getAttribute('data-owner'))
    expect(owners).toEqual([...owners].sort((x, y) => (x === y ? 0 : x === 'you' ? -1 : 1)))
    for (const r of rows) expect(whereOf(r)).not.toBe('')
  })

  it('says the part that is yours and the part that is its, and what the agent asks', async () => {
    await stage(B('deploy-fixing'))
    expect(title()).toBe('1 problem before dev')
    await stage(B('deploy-open-problem'))
    expect(title()).toBe('2 problems before dev · 1 is yours')
  })

  it('while the check runs, the title is the check', async () => {
    await stage(B('deploy-checking'))
    expect(title()).toBe('Checking billing for dev')
    // A missing secret is never a row of the problems, nor a name in the check.
    expect(text()).not.toContain('STRIPE_SECRET_KEY')
    const cards = [...el.querySelectorAll('ol.iii-cloud-pipe button')]
    expect(cards.map((l) => l.querySelector('.iii-cloud-pipe-name')?.textContent)).toEqual([
      "iii cloud's plan",
      'Local run',
      'Deploy to dev',
    ])
    // The check is on its way: the stage cards say so, and the list is busy.
    expect(el.querySelector('ol.iii-cloud-pipe')?.getAttribute('aria-busy')).toBe('true')
    expect(deployButton()?.hasAttribute('disabled')).toBe(true)
    expect(btn('Check again')?.hasAttribute('disabled')).toBe(true)
  })
})

describe('You', () => {
  it('a decision: the two ways side by side, each with its effect, the recommended one marked; the choice is the call', async () => {
    const h = await stage(B('deploy-decision'))
    const row = youItems().find((r) => r.textContent?.includes("web was changed in iii cloud's website"))
    expect(row).toBeTruthy()
    await openRow(row)
    const opts = [...(pane()?.querySelectorAll('.iii-cloud-cs-opt') ?? [])]
    expect(opts).toHaveLength(2)
    expect(opts[0].textContent).toContain('Use my compose file')
    expect(opts[0].textContent).toContain("iii cloud's value is removed")
    expect(opts[1].textContent).toContain("Keep iii cloud's value")
    expect(opts[1].textContent).toContain('Your agent changes api/worker-compose-prod.yaml to match iii cloud')
    // The file opens web to the public: the console's value is the recommended one.
    expect(opts[1].hasAttribute('data-best')).toBe(true)
    expect(opts[0].hasAttribute('data-best')).toBe(false)
    expect(opts[1].textContent).toContain('Recommended.')
    expect(opts[0].textContent).toContain('It makes the service public.')
    await click(opts[0])
    expect(lastCall(h.calls)).toEqual({
      id: 'iii-cloud::override::choose',
      payload: { environment_id: expect.any(String), setting: 'web', choice: 'file' },
    })
  })

  it("keeping the console's value hands the edit to the agent, then records the choice", async () => {
    const h = await stage(B('deploy-decision'), { ...marker })
    await openRow(youItems().find((r) => r.textContent?.includes('was changed in iii cloud')))
    await click(pane()?.querySelectorAll('.iii-cloud-cs-opt')[1])
    await flush()
    expect(handoffs(h)).toHaveLength(1)
    expect(lastCall(h.calls)).toMatchObject({
      id: 'iii-cloud::override::choose',
      payload: { setting: 'web', choice: 'console' },
    })
  })

  it("any other problem says what and why, never the agent's fix text, and never only a path", async () => {
    await stage(B('deploy-open-problem'))
    // The person's own row is the one in evidence by default.
    expect(youItems()[0].getAttribute('aria-current')).toBe('true')
    const row = youItems()[0].closest('li')
    expect(row?.textContent).toContain('A credential is written in your compose file')
    expect(row?.textContent).toContain('anyone who reads the repository can read it')
    expect(row?.textContent).not.toContain('Move the key to a secret and have the file read that secret.')
    expect(row?.textContent).toContain('api/worker-compose-prod.yaml:41')
    // The person's own row says what to do in the person's words (UX-05), never the agent's fix text.
    expect(row?.textContent).toContain('How to fix it')
    expect(row?.textContent).toContain('Rotate it if it was real, and set its value on this page instead.')
    for (const r of youItems())
      expect(r.querySelector('.iii-cloud-cs-fname > span')?.textContent?.length).toBeGreaterThan(10)
  })

  it('problems with one code and no named worker are one row with a count and their places', async () => {
    const st = structuredClone(B('deploy-open-problem'))
    const base = st.check?.problems.find((p) => p.code === 'LITERAL_CREDENTIAL')
    if (!st.check || !base) throw new Error('fixture')
    const same = (id: string, line: number) => ({
      ...base,
      id,
      code: 'UNGROUPED_WORKER',
      title: 'A worker is in no group',
      detail: null,
      line,
    })
    st.check.problems = [same('g1', 10), same('g2', 20), same('g3', 30)]
    await stage(st)
    const rows = youItems().filter((r) => r.textContent?.includes('A worker is in no group'))
    expect(rows).toHaveLength(1)
    expect(rows[0].textContent).toContain('A worker is in no group (3)')
    await openRow(rows[0])
    expect(pane()?.textContent).toContain(':10')
    expect(pane()?.textContent).toContain(':30')
  })

  it('each row says who fixes it and where it is, and yours come first', async () => {
    await stage(B('deploy-open-problem'))
    expect(problemRows().map((r) => r.getAttribute('data-owner'))).toEqual(['you', 'agent'])
    // Each row's subline is where it is, as a file and line in mono, else the stage.
    expect(problemRows().map(whereOf)).toEqual(['api/worker-compose-prod.yaml:41', 'Local run'])
    expect(problemRows()[0].querySelector('.iii-cloud-cs-fwhere')?.hasAttribute('data-mono')).toBe(true)
    // Both lock Deploy by the rule Deploy itself follows: the person's plan blocker, and the agent's blocker found
    // here (MIGRATION_NEEDS_SUPERUSER changes what a deployment does). The failed local run never locks it.
    expect([...el.querySelectorAll('.iii-cloud-cs-fgroup .iii-cloud-cs-fhead')].map((h) => h.textContent)).toEqual([
      'Locks Deploy2',
      "Doesn't lock Deploy1",
    ])
  })
})

describe('Your agent', () => {
  const ended = (record: object) =>
    ({ kind: 'check', id: 'chk-d1', terminal: true, summary: '', record }) as ChangeEvent

  it('starts without a click when auto_fix is on: once, when the check it watched ends with problems for it', async () => {
    const h = await stage({ ...B('deploy-checking'), auto_fix: true }, marker)
    expect(fixButtonsOutsideRow()).toBe(0)
    await fire(h, ended(found))
    await flush()
    expect(handoffs(h)).toHaveLength(1)
    expect(handoffs(h)[0]).toMatchObject({ payload: { kind: 'ready', check_id: 'chk-d1' } })
    await fire(h, ended({ ...found }))
    await flush()
    expect(handoffs(h)).toHaveLength(1)
  })

  it('the automatic start never shows its chat; the same hand-off by a click does', async () => {
    const draft = (h: { host: unknown }) => {
      const chat = (h.host as { chat: Record<string, unknown> }).chat
      Object.assign(chat, {
        openDraft: vi.fn(() => 'd1'),
        requestWorkingDirectoryChange: vi.fn(() => true),
        compose: vi.fn(() => 'composed'),
      })
      return chat.openDraft as ReturnType<typeof vi.fn>
    }
    const auto = await stage({ ...B('deploy-checking'), auto_fix: true }, marker)
    const autoDraft = draft(auto)
    await fire(auto, ended(found))
    await flush()
    expect(autoDraft).toHaveBeenCalledWith(expect.anything(), { show: false })
    const click1 = await stage({ ...B('deploy-checking'), auto_fix: false }, marker)
    const clickDraft = draft(click1)
    await fire(click1, ended(found))
    expect(btn('Fix with your agent')?.parentElement?.textContent).toContain(PRESS.other)
    await click(btn('Fix with your agent'))
    expect(clickDraft).toHaveBeenCalledWith(expect.anything(), { show: true })
    // Only the click says it was pressed: the page starts the other by itself.
    expect(handoffs(auto).map((c) => c.payload?.pressed)).toEqual([undefined])
    expect(handoffs(click1).map((c) => c.payload?.pressed)).toEqual([true])
  })

  it('the button of a problem names the pull request when the environment is production', async () => {
    const h = await stage(
      withProduction({ ...B('deploy-checking'), auto_fix: false }, found.environment_id, true),
      marker,
    )
    await fire(h, ended(found))
    expect(btn('Fix with your agent')?.parentElement?.textContent).toContain(PRESS.production)
  })

  it('while "Do it for me" works, the button of a problem says that its agent gets it, and what that agent does', async () => {
    const env = found.environment_id
    const s = { ...B('deploy-problems'), secrets: [] }
    for (const [production, words] of [
      [false, TO_AUTO.other('dev')],
      [true, TO_AUTO.production('dev')],
    ] as const) {
      await stage(withAuto(withProduction(s, env, production), env), marker)
      const beside = btn('Send to your agent')?.parentElement?.textContent
      expect(beside).toContain(words)
      // Not the words of a fix of its own.
      expect(beside).not.toContain('Your agent edits a copy')
    }
  })

  it('while the message of "Do it for me" is not sent, the button of a problem leads to it (D-119)', async () => {
    const openDraft = vi.fn(() => 'd-unsent')
    const openScreen = vi.fn()
    const s = withUnsentAuto({ ...B('deploy-problems'), secrets: [] }, found.environment_id)
    const id = s.agent!.handoff_id
    const h = await stage(s, { 'iii-cloud::handoff': { id, marker: '[m]', reused: true, sent: false } }, { openScreen })
    const chat = (h.host as unknown as { chat: Record<string, unknown> }).chat
    Object.assign(chat, { openDraft, requestWorkingDirectoryChange: vi.fn(() => true) })
    const button = () => el.querySelector('.iii-cloud-cs-fixask button')
    expect(button()?.textContent).toBe('Open chat')
    const beside = button()?.parentElement?.textContent
    expect(beside).toContain('The message is in the chat. Send it to start your agent.')
    expect(beside).not.toMatch(/already working|without asking/)
    // This tab does not know that chat: the same message opens again, and it is not the problem's own.
    await click(button())
    await flush()
    expect(handoffs(h).map((c) => c.payload?.kind)).toEqual(['auto'])
    expect(openDraft).toHaveBeenCalledTimes(1)
    // From then on it only goes there, and says what is left to do.
    await click(button())
    await flush()
    expect(openScreen).toHaveBeenLastCalledWith(expect.objectContaining({ screen: 'chat:d-unsent' }))
    expect(handoffs(h)).toHaveLength(1)
    expect([...el.querySelectorAll('[aria-live=polite]')].map((x) => x.textContent)).toContain(
      'The message is in the chat. Send it to start your agent.',
    )
  })

  it('Do it for me asks how far to go and opens the chat with the message ready, not sent', async () => {
    const h = await stage({ ...B('deploy-checking'), auto_fix: false }, marker)
    const chat = (h.host as unknown as { chat: Record<string, unknown> }).chat
    const openDraft = vi.fn(() => 'd1')
    Object.assign(chat, {
      openDraft,
      requestWorkingDirectoryChange: vi.fn(() => true),
      compose: vi.fn(() => 'composed'),
    })
    await fire(h, ended(found))
    await flush()
    await click(btn('Do it for me'))
    expect(handoffs(h)).toHaveLength(0)
    const choices = [...el.querySelectorAll('[role=dialog] button')].map((b) => b.textContent)
    // The recommended one first and marked; each choice is tied to its explanation.
    expect(choices[0]).toMatch(/\(recommended\)$/)
    expect(el.querySelector('[role=dialog] button[aria-describedby]')?.getAttribute('aria-describedby')).toMatch(
      /^iii-cloud-auto-/,
    )
    expect(text()).toContain('pick its model, then send it')
    await click(btn('Get it production-ready') ?? btn('Get it production-ready (recommended)'))
    expect(handoffs(h)[0].payload).toMatchObject({ kind: 'auto', mode: 'production', draft: true })
    // The click path: the draft is shown, and nothing is submitted.
    expect(openDraft).toHaveBeenCalledWith(expect.anything(), { show: true })
    expect(chat.compose as Mock).not.toHaveBeenCalled()
  })

  it('an automatic hand-off whose chat could not be moved into the worktree is left unsent', async () => {
    const h = await stage(B('deploy-checking'), marker)
    const compose = vi.fn(() => 'composed')
    const chat = (h.host as unknown as { chat: Record<string, unknown> }).chat
    Object.assign(chat, { openDraft: vi.fn(() => 'd1'), requestWorkingDirectoryChange: vi.fn(() => false), compose })
    await handOff(h.host, B('deploy-checking'), 'ready', undefined, undefined, undefined, { auto: true })
    expect(compose).toHaveBeenCalledWith(expect.objectContaining({ sessionId: 'd1', submit: false }))
  }, 20_000)

  it('starts by itself only with auto_fix on: not when it is off or absent; the page offers the buttons instead', async () => {
    const on = await stage({ ...B('deploy-checking'), auto_fix: true }, marker)
    await fire(on, ended(found))
    await flush()
    expect(handoffs(on)).toHaveLength(1)
    const absent = await stage(B('deploy-checking'), marker)
    await fire(absent, ended(found))
    await flush()
    expect(handoffs(absent)).toHaveLength(0)
    const off = await stage({ ...B('deploy-checking'), auto_fix: false }, marker)
    await fire(off, ended(found))
    await flush()
    expect(handoffs(off)).toHaveLength(0)
    // It does not go quiet: the row in evidence offers it.
    await click(btn('Fix with your agent'))
    expect(handoffs(off)).toHaveLength(1)
  })

  it('never with an agent active, nor for a check the agent asked for; there is no checkbox', async () => {
    const busy = await stage(
      { ...B('deploy-checking'), agent: { ...B('deploy-fixing').agent!, kind: 'import' } },
      marker,
    )
    await fire(busy, ended(found))
    await flush()
    expect(handoffs(busy)).toHaveLength(0)
    const asked = await stage(B('deploy-checking'), marker)
    await fire(asked, ended({ ...found, handoff_id: 'ho-x' }))
    await flush()
    expect(handoffs(asked)).toHaveLength(0)
    expect(el.querySelector('input[type=checkbox]')).toBeNull()
    expect(text()).not.toContain('Start my agent')
  })

  it('a message left in the chat for the person to send: the bar says to send it, nothing is marked fixing', async () => {
    const fixing = B('deploy-fixing')
    await stage({ ...fixing, agent: { ...fixing.agent!, state: 'starting', session_id: null, draft: true } })
    const bar = region('Your agent')
    expect(bar?.textContent).toContain('Send the message in the chat')
    expect(bar?.textContent).toContain('Your agent starts when you send it.')
    expect(bar?.textContent).not.toMatch(/is starting|is fixing/)
    expect(pane()?.textContent).toContain('The message is in the chat. Send it to start your agent.')
  })

  it('working: its window (steps, what it did last, Stop and Open full chat), its row marked fixing', async () => {
    const openScreen = vi.fn()
    const h = await stage(B('deploy-fixing'), { 'iii-cloud::handoff::stop': {} }, { openScreen })
    const bar = region('Your agent')
    expect(bar?.querySelector('.iii-cloud-mini-head')?.textContent).toMatch(/Your agent.*Working· 4 min/)
    // What it did last (the feed has none here: the status's own line) is one of its lines.
    expect(bar?.querySelector('.iii-cloud-mini-lines')?.textContent).toContain(
      'Removing pg_stat_statements from 0008_trgm.sql',
    )
    // The window floats over the page: the page stays whole under it, the check and the list are still there.
    expect(el.querySelector('.iii-cloud-cs')?.contains(bar as Element)).toBe(false)
    expect(bar?.closest('.iii-cloud-mini-slot')?.parentElement?.lastElementChild).toBe(
      bar?.closest('.iii-cloud-mini-slot'),
    )
    expect(el.querySelector('.iii-cloud-cs')?.contains(region('What the check found') as Element)).toBe(true)
    // Stop is in the composer beside Send, the way into the full chat at the foot.
    expect(
      [...(bar?.querySelectorAll('.iii-cloud-mini-field button, .iii-cloud-mini-foot button') ?? [])].map(
        (b) => b.textContent,
      ),
    ).toEqual(['Stop', '', 'Open full chat'])
    const lines = agentLines()
    expect(lines).toHaveLength(1)
    expect(lines[0].querySelector('[data-mark=work]')).toBeTruthy()
    // Its row in the detail says the same, with the chat one press away: no button to hand it over again.
    expect(pane()?.textContent).toContain('Your agent is fixing this')
    expect(btn('Fix with your agent')).toBeNull()
    await click(btn('Open chat'))
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:sess-1', relativeTo: 'ext:iii-cloud', reuseBeside: true })
    // The chat is beside the page: its window is the pill, one press away.
    await click(el.querySelector('.iii-cloud-mini-pill'))
    await click(btn('Stop'))
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain(
      'Its commits so far stay on iii-cloud/ready-dev.',
    )
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Stop the agent'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::handoff::stop', payload: { id: 'ho-d' } })
  })
})

describe('what is not on the screen any more', () => {
  it('no Details and no "What this deploy does": the warnings are the list\'s last row, opened in place', async () => {
    await stage({ ...B('deploy-fixing'), skipped_values: ['SENTRY_DSN'] })
    expect(region('Details')).toBeNull()
    expect(region('What this deploy does')).toBeNull()
    expect(text()).not.toMatch(/Done \d+ · Warnings \d+ · Checks \d+/)
    // The warnings are rows of the list: nothing to show or hide.
    expect(btn('Show them')).toBeNull()
    expect(btn('Hide them')).toBeNull()
  })
})

describe('the confirmation says what the deploy does', () => {
  const dev = B('deploy-passed')
  it("the footer gives the last deploys' real range, to the second, from iii cloud's list", async () => {
    const b = boards['deploy-review']
    await stage(b.status, cloudAnswers(b.cloud ?? {}))
    expect((await confirmation())?.textContent).toContain(
      'dev serves #5 until the new deployment is live. It takes about 3 min; the last deploys took 2 min 50 s to 3 min 20 s.',
    )
  })

  it('passed: the title, the check, no list on the screen; the confirmation lists the commits and the release command; Deploy deploys', async () => {
    const h = await stage(dev, { 'iii-cloud::deploy': { id: 'dep-9', number: 9 } })
    expect(title()).toMatch(PASSED)
    expect(stageCard("iii cloud's plan")?.textContent).toContain('No problems')
    // The fixture's agent is done: on the Check its next action is this head (Deploy), so neither "Open the check" nor
    // "Do it for me" (a passed check with no agent offers it). Deploy has no ellipsis.
    expect(btn('Open the check')).toBeNull()
    expect(btn('Do it for me')).toBeNull()
    expect(btn('Deploy to dev')).toBeTruthy()
    expect(el.querySelector('.iii-cloud-cs-verdict .iii-cloud-mono')?.textContent).toBe('9c04e7f')
    expect(stageCard('Local run')?.textContent).toContain('Passed')
    expect(stageCard('Deploy to dev')?.textContent).toContain('Open')
    expect(region('What this deploy does')).toBeNull()
    expect(text()).toContain('api/worker-compose-prod.yaml')
    expect(el.querySelector('input[type=checkbox]')).toBeNull()
    // Pressing it deploys nothing: it asks, with what the deploy does.
    const dialog = await confirmation()
    expect(h.calls.some((c) => c.id === 'iii-cloud::deploy')).toBe(false)
    const rows = dialog?.querySelector('.iii-cloud-cs-does')?.textContent ?? ''
    expect(rows).toContain('What this deploy does')
    expect(rows).toContain('See changes')
    // The release command is the one the local run ran; a database row only when the plan creates one.
    expect(rows).toContain('Runs db:migrate before the new version starts')
    expect(rows).not.toContain('Creates a shared')
    expect(rows).not.toContain('Not checked here')
    expect(rows).toContain("Only you can confirm this; your agent can't.")
    // A passed check on a non-production environment needs no typed name.
    expect(dialog?.querySelector('input')).toBeNull()
    await confirmDeploy()
    expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({ check_id: 'chk-d4' })
    expect(h.go).toHaveBeenCalledWith({ at: 'deploy', env: expect.any(String), deploy: 'dep-9' })
  })

  it("an assisted deploy says the agent's fixes land on the environment's branch and the person's branch is not changed", async () => {
    // Newest first: two commits by the agent, then the last one the folder gave (the workspace's from_head).
    const commits = [
      { sha: 'a'.repeat(40), message: 'Pin search' },
      { sha: 'b'.repeat(40), message: 'Fix it' },
      { sha: 'e41a7c3'.padEnd(40, '0'), message: 'Search worker' },
    ]
    await stage({ ...dev, check: { ...passed, commits } })
    // The line under the title counts them; the confirmation says where they land.
    expect(text()).toContain("3 commits dev doesn't have, 2 by your agent")
    // `dev` is not production: an assisted deploy puts the fixes on the environment's own branch, never on billing.
    expect((await confirmation())?.textContent).toContain(
      "After the deploy, dev has your agent's 2 fixes, and billing is not changed",
    )
  })

  it("names the person's commits that stay behind, on the review and in what the deploy does (D-194)", async () => {
    const mine = { sha: 'e41a7c3'.padEnd(40, '0'), message: 'Explica as trocas' }
    const later = { sha: 'f'.repeat(40), message: 'Prepara as ofertas da semana' }
    const commits = [{ sha: 'a'.repeat(40), message: 'Add the lock' }, mine]
    const at = (unsent?: (typeof mine)[]): Status => ({
      ...dev,
      project: { ...dev.project!, checkout: { ...dev.project!.checkout, unsent } },
      check: { ...passed, commits },
    })
    await stage(at([later, mine]))
    const left = 'Leaves out your commit Prepara as ofertas da semana, not on GitHub yet'
    expect(text()).toContain(left)
    expect((await confirmation())?.textContent).toContain(left)
    // Nothing goes, and there is something of theirs that doesn't.
    await stage({ ...at([later]), check: { ...passed, commits: [] } })
    expect(text()).toContain(`that dev doesn't have. ${left}`)
    // All of it goes, or the worker doesn't say.
    for (const none of [[mine], undefined]) {
      await stage(at(none))
      expect(text()).not.toContain('Leaves out')
    }
  })

  it("names the person's commits that GitHub doesn't have: they go in the deploy", async () => {
    const mine = { sha: 'e41a7c3'.padEnd(40, '0'), message: 'Explica as trocas' }
    const commits = [{ sha: 'a'.repeat(40), message: 'Add the lock' }, mine]
    await stage({ ...dev, check: { ...passed, commits, unsent: [mine] } })
    const one = 'Includes your commit Explica as trocas, not on GitHub yet'
    expect(text()).toContain(`2 commits dev doesn't have, 1 by your agent. ${one}`)
    expect((await confirmation())?.textContent).toContain(one)
  })

  it('knows one of theirs that the agent brought by the identifier it has in their folder (D-244)', async () => {
    const mine = { sha: 'e41a7c3'.padEnd(40, '0'), message: 'Explica as trocas' }
    const asked = { sha: 'b'.repeat(40), message: 'Mostra o telefone' }
    const commits = [{ ...asked, sha: 'c'.repeat(40) }, { sha: 'a'.repeat(40), message: 'Add the lock' }, mine]
    const checkout = { ...dev.project!.checkout, unsent: [asked, mine] }
    const check = { ...passed, commits, unsent: [asked, mine] }
    await stage({ ...dev, project: { ...dev.project!, checkout }, check })
    expect(text()).toContain("3 commits dev doesn't have, 1 by your agent. Includes your 2 commits")
    expect(text()).not.toContain('Leaves out')
  })

  it('counts them when there are several, and says nothing when there is none', async () => {
    const unsent = ['One', 'Two', 'Three', 'Four'].map((message, i) => ({ sha: `${i}`.repeat(40), message }))
    await stage({ ...dev, check: { ...passed, commits: unsent, unsent } })
    expect(text()).toContain('Includes your 4 commits, not on GitHub yet: One, Two, Three and 1 more')
    await stage({ ...dev, check: { ...passed, commits: unsent } })
    expect(text()).not.toContain('Includes your')
  })

  it("a check that went live doesn't say that its commits are missing there (D-219)", async () => {
    const mine = { sha: 'e41a7c3'.padEnd(40, '0'), message: 'Explica as trocas' }
    const commits = [{ sha: passed.commit, message: 'Add the lock' }, mine]
    const at = (deploy: Partial<Status['deploys'][number]>, check: Partial<typeof passed> = {}): Status => ({
      ...dev,
      check: { ...passed, commits, unsent: [mine], ...check },
      deploys: [
        {
          ...failedDeploy,
          id: 'dep-90',
          number: 90,
          environment_id: passed.environment_id,
          check_id: null,
          outcome: 'ready',
          status: 'ready',
          error: null,
          failure: null,
          ...deploy,
        },
        ...dev.deploys,
      ],
    })
    const code = () => region('What it checked')?.textContent
    const same = { commit: { sha: passed.commit, message: null } }
    // This very commit, and one merged with a squash, which is live in another commit.
    for (const s of [at(same), at({ commit: { sha: 'd'.repeat(40), message: null } }, { went_up: true })]) {
      await stage(s)
      expect(code()).toContain('billing: 2 commits deployed to dev')
      expect(code()).toContain(', 1 by your agent')
      expect(text()).not.toContain("2 commits dev doesn't have")
      expect(text()).not.toContain('not on GitHub yet')
    }
    // A commit made since is still left out of what is live.
    const later = { sha: 'f'.repeat(40), message: 'Prepara as ofertas' }
    const s = at(same)
    await stage({ ...s, project: { ...s.project!, checkout: { ...s.project!.checkout, unsent: [later, mine] } } })
    expect(code()).toContain(', 1 by your agent. Leaves out your commit Prepara as ofertas, not on GitHub yet')
    // On its way, or failed: dev doesn't have them.
    for (const outcome of ['running', 'failed'] as const) {
      await stage(at({ ...same, outcome }, { went_up: true }))
      expect(code()).toContain("billing: 2 commits dev doesn't have")
    }
  })

  // An environment that is not production, on the default branch, with no pull request anywhere.
  const onDefault = (brief?: boolean): Status => {
    const p = dev.project!
    const env = { ...p.environment!, name: 'test', production: false, branch: 'main' }
    return {
      ...dev,
      pr: null,
      project: {
        ...p,
        default_branch: 'main',
        environment: env,
        environments: [{ ...env }, { ...env, id: 'other-prod', name: 'prod', production: true }],
      },
      ...(brief === undefined
        ? {}
        : {
            handoff_brief: {
              ...(dev.handoff_brief ?? ({} as NonNullable<Status['handoff_brief']>)),
              pushes_directly: brief,
            },
          }),
    }
  }

  it('an assisted deploy of an environment on the default branch: no pull request, its own branch, Deploy enabled', async () => {
    // Whatever the hand-off's brief says: the page decides from production alone.
    for (const brief of [undefined, false, true]) {
      const h = await stage(onDefault(brief), { 'iii-cloud::deploy': { id: 'dep-9', number: 9 } })
      expect(text()).not.toContain('Ask your agent to open')
      expect(btn('Deploy to test')?.hasAttribute('disabled')).toBe(false)
      const dialog = (await confirmation())?.textContent ?? ''
      expect(dialog, String(brief)).toContain('This pushes 9c04e7f to iii-cloud/test and starts the deploy')
      expect(dialog).toContain('test moves from main to its own branch, iii-cloud/test. main is not pushed.')
      await confirmDeploy()
      expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({ check_id: dev.check!.id })
    }
  })

  it('the confirmation says a merge into the branch no longer deploys it, whether or not something serves it yet (DJ-10)', async () => {
    await stage(onDefault(), cloudAnswers({}))
    expect((await confirmation())?.textContent).toContain('no longer deploys')
    const s = onDefault()
    const env = s.project!.environment!.id
    const serving = {
      id: serving5.id,
      number: serving5.number,
      environment_id: env,
      type: 'push',
      status: 'ready',
      current: true,
      commit: { sha: serving5.commit.sha },
      triggered_by: { user_id: null, api_key_id: null },
      created_at: serving5.created_at,
      finished_at: null,
    }
    await stage(
      { ...s, deploys: [serving5] },
      cloudAnswers({ [apiPath('/deployments', env)]: { deployments: [serving] } }),
    )
    expect((await confirmation())?.textContent).toContain(
      'After this deploy, a merge into main no longer deploys test.',
    )
  })

  it('a reused run says when it really ran, and "Run it again" forces a real one', async () => {
    const reused = { ...passed.run, reused: true, finished_at: '2026-11-27T11:30:00.000Z' } as NonNullable<
      typeof passed.run
    >
    const h = await stage({ ...dev, check: { ...passed, run: reused } })
    // a reused run is still a pass
    expect(title()).toMatch(PASSED)
    expect(btn('Deploy to dev')?.hasAttribute('disabled')).toBe(false)
    // Its line says when it really ran, and its foot has the quiet action.
    expect(lineOf('Local run').textContent).toMatch(/Passed at (?:\d+ \w+ )?\d\d:\d\d, not run again: nothing changed/)
    await openStage('Local run')
    await click(btn('Run it again'))
    await flush()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::check').at(-1)?.payload).toMatchObject({
      run: true,
      force: true,
      from_page: true,
    })
  })

  it('a deployment of dev still going locks the button and says so, with Follow', async () => {
    const going = boards['deploy-follow-running'].status.deploys[0]
    const h = await stage({
      ...dev,
      deploys: [{ ...going, check_id: 'other', environment_id: dev.project?.environment?.id ?? '' }],
    })
    expect(btn('Deploy to dev')?.hasAttribute('disabled')).toBe(true)
    expect(text()).toContain('Deployment #6 to dev is already running')
    await click(btn('Watch deployment #6'))
    expect(h.go).toHaveBeenCalledWith({ at: 'deploy', env: expect.any(String), deploy: 'dep-6' })
  })

  it('production asks for its name before it deploys', async () => {
    const h = await stage(
      { ...base, check: ready, checks: [], pr },
      { 'iii-cloud::deploy': { id: 'dep-1', number: 1 } },
    )
    await click(btn('Merge and deploy to production…'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::deploy')).toBe(false)
    await type(el.querySelector('[role=dialog] input'), 'production')
    await click([...el.querySelectorAll('[role=dialog] button')].find((b) => b.textContent === 'Merge and deploy'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({ check_id: ready.id, pr: pr.number })
  })
})

describe('when the check cannot finish', () => {
  it('the local run cannot start (no Docker): the plan still shows, with Run again', async () => {
    const h = await stage(B('state-docker'))
    // The check's own trouble is in the line of the local run, open, with its way on.
    await openStage('Local run')
    expect(lineOf('Local run').textContent).toContain("Docker isn't installed on this machine")
    expect(lineOf('Local run').getAttribute('aria-pressed')).toBe('true')
    expect(text()).toContain('The local run starts a database and your workers in containers.')
    expect(text()).toContain('How to install Docker')
    await click(btn('Run again'))
    // The person asked for it here: the worker may notify a waiting agent for it.
    expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::check', payload: { from_page: true } })
  })

  it('out of date: the source moved after the check; the deploy stays locked', async () => {
    await stage(B('state-outdated'))
    // Said in the facts strip, under Checked, with the way on.
    const facts = el.querySelector('.iii-cloud-cs-facts')
    expect(facts?.textContent).toContain('billing moved after the check')
    const tip = [...(facts?.querySelectorAll('button') ?? [])].find((b) =>
      /^Check [0-9a-f]{7}$/.test(b.textContent ?? ''),
    )
    expect(tip).toBeTruthy()
    expect(tip?.hasAttribute('disabled')).toBe(false)
    expect(btn('Deploy to dev')?.hasAttribute('disabled')).toBe(true)
    // Short enough for the narrow column: what stays behind is in the confirmation.
    expect(
      [...(facts?.querySelectorAll('button') ?? [])].some((b) => /^Deploy [0-9a-f]{7}$/.test(b.textContent ?? '')),
    ).toBe(true)
    // The lock says what to do first.
    expect(text()).toMatch(/Check [0-9a-f]{7} first\./)
  })

  it('a quiet agent: no progress, with the chat and Stop', async () => {
    await stage(B('state-stalled'), {}, { openScreen: vi.fn() })
    expect(region('Your agent')?.textContent).toContain('No progress for 10 min')
    expect(btn('Stop')).toBeTruthy()
  })

  it('a hand-off whose chat never started has no bar here: the page says it once, above every screen', async () => {
    const stopped = B('state-stopped')
    const why = "The chat didn't start. Hand it off again from the page."
    await stage({ ...stopped, agent: { ...stopped.agent!, state: 'stopped', note: why, question: null } })
    expect(text()).not.toContain("The chat didn't start")
    expect(text()).not.toContain('asks you one thing')
    expect(text()).not.toContain('has a question')
  })

  it('a stopped agent: what it could not fix, ask it to finish or check again', async () => {
    const stopped = B('state-stopped')
    await stage(stopped)
    // The worker ended it and says why: the notice says that alone, and never that the person stopped it.
    expect(region('Your agent')?.textContent).toContain('Your agent stopped')
    expect(region('Your agent')?.textContent).not.toContain('You stopped')
    expect(region('Your agent')?.textContent).toContain(stopped.agent!.note)
    expect(region('Your agent')?.textContent).not.toContain('still its to fix')
    // No second way to the agent in the notice: the head and the detail have theirs.
    expect(fixButtonsOutsideRow()).toBe(0)
    expect(btn('Check again')).toBeTruthy()
    // No reason given: the problems left; "You stopped" only when the page knows Stop was pressed.
    const quiet = { ...stopped, agent: { ...stopped.agent!, note: null } }
    await stage(quiet)
    expect(region('Your agent')?.textContent).toContain('Your agent stopped')
    expect(region('Your agent')?.textContent).toContain('1 problem is still its to fix.')
    const h = await stageLive(quiet)
    hubOf(h.host).markStopped(quiet.check!.environment_id, true)
    await h.show({ ...quiet })
    expect(region('Your agent')?.textContent).toContain('You stopped your agent')
    // It ended without fixing everything: read what it tried, or ask it to finish.
    await stage({ ...stopped, agent: { ...stopped.agent!, state: 'done' } })
    expect(region('Your agent')?.textContent).toContain("Your agent couldn't fix 1 problem")
    expect(btn('Ask your agent to finish')).toBeTruthy()
  })

  it('an agent that fixed the one problem it was asked says so, and that another is left, with its button (D-183)', async () => {
    const stopped = B('state-stopped')
    const open = stopped.check!.problems.find((p) => p.severity === 'block' && p.owner === 'agent')!
    const second = { ...open, id: 'second', title: 'The second one', file: 'worker/second.py' }
    const ended = (state: 'done' | 'stopped', asked: string[], problems = [open]) => ({
      ...stopped,
      check: { ...stopped.check!, problems },
      agent: { ...stopped.agent!, state, note: null, problem_ids: asked },
    })
    const said = () => region('Your agent')?.textContent

    const h = await stage(ended('done', ['the one it fixed']))
    expect(said()).toContain('Your agent fixed what you asked')
    expect(said()).toContain('Another problem still locks Deploy.')
    expect(said()).not.toContain("couldn't")
    await click(
      [...region('Your agent')!.querySelectorAll('button')].find((b) => b.textContent === 'Fix with your agent'),
    )
    expect(h.calls.filter((c) => c.id === 'iii-cloud::handoff').at(-1)?.payload).toMatchObject({
      kind: 'ready',
      problem_ids: [open.id],
      pressed: true,
    })

    await stage(ended('done', ['the one it fixed'], [open, second]))
    expect(said()).toContain('2 other problems still lock Deploy.')
    expect(said()).toContain('Fix with your agent')

    // One of the two it was asked is still there: only that one is what it could not fix.
    await stage(ended('done', ['the one it fixed', open.id], [open, second]))
    expect(said()).toContain("Your agent couldn't fix 1 problem")
    await stage(ended('stopped', ['the one it fixed', open.id], [open, second]))
    expect(said()).toContain('1 problem is still its to fix.')
    await stage(ended('stopped', ['the one it fixed']))
    expect(said()).toContain('Another problem still locks Deploy.')

    // The local run it was asked to fix did not pass.
    await stage(ended('done', ['local_run']))
    expect(said()).toContain("Your agent couldn't fix 1 problem")
  })

  it('signed out: sign in again, nothing else is lost', async () => {
    const h = await stage(B('state-signedout'))
    // In the line of the plan, which could not be read.
    expect(lineOf("iii cloud's plan").textContent).toContain('Your iii cloud sign-in expired')
    await openStage("iii cloud's plan")
    await click(btn('Sign in again'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::connect', payload: { method: 'browser' } })
  })
})

describe('a narrow pane', () => {
  it('one column; the primary action is in a bar at the bottom, not in the header', async () => {
    await stage(B('deploy-passed'), {}, { narrow: true })
    expect(el.querySelector('.iii-cloud-cs[data-narrow]')).toBeTruthy()
    // The actions sit under the title, in the head: there is no bar at the foot.
    expect(el.querySelector('.cl-pagehead-actions')?.textContent).toContain('Deploy to dev')
    expect(el.querySelector('.iii-cloud-cs-bar')).toBeNull()
  })
})

describe('the review: what a check that is not ready still offers', () => {
  const noAgent = (s: Status) => ({ ...s, agent: null, handoff_brief: null })
  const deployButtons = () =>
    [...el.querySelectorAll('button:not(.iii-cloud-pipe-step)')].filter((b) => /^Deploy\b/.test(b.textContent ?? ''))

  it('a run that waits for a value is not a failure: no error is shown', async () => {
    const blocked = {
      ...passed,
      ready: false,
      deployable: false,
      plan: { ...passed.plan, status: 'blocked' as const },
    }
    for (const code of ['RUN_WAITS_FOR_VALUES']) {
      const waits = Object.assign(new Error('The local run waits.'), { code })
      const h = await stage(noAgent({ ...B('deploy-passed'), check: blocked }), { 'iii-cloud::check': waits })
      await click(btn('Check again'))
      expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::check' })
      expect(text()).not.toContain('The local run waits')
      expect(text()).not.toContain('starts once the value is saved')
      expect(text()).not.toContain('Something went wrong')
    }
  })

  it('Check again is always beside Deploy; Deploy is open when iii cloud accepts the commit and the local run did not pass', async () => {
    const blocked = {
      ...passed,
      ready: false,
      deployable: false,
      plan: { ...passed.plan, status: 'blocked' as const },
    }
    const quiet = await stage(noAgent({ ...B('deploy-passed'), check: blocked }))
    expect(btn('Check again')?.getAttribute('data-variant')).toBe('secondary')
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
    await click(btn('Check again'))
    expect(lastCall(quiet.calls)).toMatchObject({ id: 'iii-cloud::check', payload: { from_page: true } })
    // iii cloud's plan accepts it but it did not pass here: Deploy is open, and a line under the title says why.
    await stage(noAgent({ ...B('deploy-passed'), check: { ...passed, ready: false } }))
    expect(btn('Check again')?.getAttribute('data-variant')).toBe('secondary')
    expect(deployButtons().some((b) => !b.hasAttribute('disabled'))).toBe(true)
    expect(text()).toContain('Not everything was checked here')
    await stage(B('deploy-problems'))
    expect(btn('Check again')?.getAttribute('data-variant')).toBe('secondary')
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
  })

  it('"Deploy without it" obeys every lock of the primary deploy: another deployment, signed out, a deploy being sent', async () => {
    const outdated = B('state-outdated')
    const without = () => deployButtons().find((b) => /^Deploy [0-9a-f]{7}$/.test(b.textContent ?? ''))
    await stage(outdated)
    expect(without()?.hasAttribute('disabled')).toBe(false)
    await stage({ ...outdated, deploys: B('state-busy').deploys })
    expect(without()?.hasAttribute('disabled')).toBe(true)
    await stage({ ...outdated, connection: { ...outdated.connection, status: 'expired' } })
    expect(without()?.hasAttribute('disabled')).toBe(true)
    const sending = await stage(outdated, { 'iii-cloud::deploy': () => new Promise(() => undefined) })
    await click(without())
    await confirmDeploy()
    expect(sending.calls.some((c) => c.id === 'iii-cloud::deploy')).toBe(true)
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
  })

  it('an agent the person stopped is not started again when the check ends; "Fix with your agent" is', async () => {
    // A check runs and the agent works; the person presses Stop (as on screen), the agent ends, the check ends.
    const working = B('deploy-fixing')
    const h = await stage(working, { ...marker, 'iii-cloud::handoff::stop': {} })
    await act(async () => hubOf(h.host).checking(1))
    await click(btn('Stop'))
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Stop the agent'))
    await act(async () => hubOf(h.host).checking(-1))
    await fire(h, {
      kind: 'agent',
      id: 'ho-d',
      terminal: true,
      summary: '',
      record: { ...working.agent, state: 'stopped' },
    } as ChangeEvent)
    const ended = { ...found, id: 'chk-end', checked_at: new Date(Date.now() + 60_000).toISOString() }
    await fire(h, { kind: 'check', id: 'chk-end', terminal: true, summary: '', record: ended } as ChangeEvent)
    await flush()
    expect(handoffs(h)).toHaveLength(0)
    // The way back is on screen: the stopped agent's bar says it, the head's Do it for me and the detail's button ask.
    expect(region('Your agent')?.textContent).toContain('You stopped your agent')
    await click(btn('Fix with your agent'))
    expect(handoffs(h)).toHaveLength(1)
  })

  it('an event older than one already applied is dropped: a run never goes back to a stage or a log it passed', async () => {
    const s = B('deploy-checking')
    const c = s.check!
    const run = { ...(c.run ?? B('deploy-passed').check!.run!), check_id: c.id, status: 'running' as const }
    const h = await stage(s)
    const shown = () => hubOf(h.host).get().status?.check
    const ev = (kind: 'run' | 'check', log: string, rev: number, ready = false) =>
      fire(h, {
        kind,
        id: kind === 'run' ? run.id : c.id,
        terminal: false,
        summary: '',
        record: kind === 'run' ? { ...run, log_tail: [log] } : { ...c, ready, run: { ...run, log_tail: [log] } },
        rev,
      } as ChangeEvent)
    await ev('run', 'new', 20)
    // The check's event of an earlier moment arrives after: its run is older than the one shown, its own fields are not.
    await ev('check', 'old', 10, true)
    expect(shown()?.run?.log_tail).toEqual(['new'])
    expect(shown()?.ready).toBe(true)
    // A run older than a check already applied is dropped.
    await ev('check', 'newest', 30)
    await ev('run', 'stale', 25)
    expect(shown()?.run?.log_tail).toEqual(['newest'])
    expect(shown()?.ready).toBe(false)
  })

  it('a run whose stages are all done but that still stops what it started says so, not Starting', async () => {
    const s = B('deploy-checking')
    const c = s.check!
    const base = c.run ?? B('deploy-passed').check!.run!
    const run = {
      ...base,
      check_id: c.id,
      status: 'running' as const,
      stages: base.stages.map((x) => ({ ...x, status: 'passed' as const })),
    }
    await stage({ ...s, check: { ...c, run } })
    expect(pipe()?.textContent).toContain('Stopping what it started here')
    expect(pipe()?.textContent).not.toContain('Starting')
  })

  it('the automatic hand-off does not start on the check of a source the person replaced', async () => {
    const running = {
      ...found,
      id: 'chk-run',
      run: { ...found.run!, status: 'running' as const },
      handoff_id: null,
    }
    const h = await stageLive({ ...B('deploy-checking'), check: running }, marker)
    // Change → use (the source is replaced while the check runs) → the new check is refused → the old one ends, and
    // the worker says it is stale.
    const ended = { ...found, id: 'chk-run', checked_at: new Date(Date.now() + 60_000).toISOString(), handoff_id: null }
    await h.show({ ...B('deploy-checking'), check: ended, check_stale: true })
    await flush()
    expect(handoffs(h)).toHaveLength(0)
  })

  it("on a replaced source none of the old check's notices offer work, and Check again checks the picked file", async () => {
    const stopped = B('state-stopped')
    const h = await stageLive(stopped, { 'iii-cloud::check': {} })
    expect(btn('Fix with your agent')).toBeTruthy()
    const env = stopped.check!.environment_id
    hubOf(h.host).setPickedManifest(env, 'api/worker-compose.staging.yaml')
    await h.show({ ...stopped, check_stale: true })
    expect(btn('Fix with your agent')).toBeNull()
    expect(btn('Bring it into the check')).toBeNull()
    expect(btn('Read what it tried')).toBeNull()
    // The retry checks what was picked with the change, not the old check's file.
    await click(btn('Check again'))
    expect(lastCall(h.calls)).toMatchObject({
      id: 'iii-cloud::check',
      payload: { run: true, from_page: true, manifest: 'api/worker-compose.staging.yaml' },
    })
  })

  const runningOf = (s: Status, over: object) => ({
    ...(boards['deploy-review'].status.deploys.at(0) ?? serving5),
    id: 'dep-run',
    number: 9,
    environment_id: s.check!.environment_id,
    status: 'in_progress' as const,
    outcome: 'running' as const,
    finished_at: null,
    ...over,
  })

  it('a deployment going that is not the newest also stops Deploy: the shared lock counts every running one', async () => {
    const s = B('deploy-passed')
    const newest = {
      ...serving5,
      id: 'dep-newest',
      number: 10,
      environment_id: s.check!.environment_id,
      // Before the check ran: the "environment changed after the check" notice does not fire; only the shared lock does.
      created_at: '2020-01-01T00:00:00.000Z',
    }
    await stage({ ...s, deploys: [newest, runningOf(s, { check_id: null }), ...s.deploys] })
    expect(btn('Watch deployment #9')).toBeNull()
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
    expect(text()).toContain('Deployment #9 is still going.')
  })

  it("a held deployment is this machine's only by the worker's markers (check_id, approved, created); a pr or the check's commit alone is elsewhere", async () => {
    const s = B('deploy-passed')
    const base = {
      status: 'needs_action' as const,
      type: 'push',
      check_id: null,
      approved_by_worker: false,
      from_console: true,
      created_at: new Date(Date.now() + 1000).toISOString(),
    }
    const ours: Record<string, object> = {
      'its merge (pr and check_id)': { ...base, pr: 5, check_id: s.check!.id },
      'the worker approved it': { ...base, approved_by_worker: true },
      'the worker created it': { ...base, from_console: false },
    }
    // Ours: it counts as going. The screen follows it by its number, and Deploy waits for it.
    for (const [why, over] of Object.entries(ours)) {
      await stage({ ...s, deploys: [runningOf(s, { id: 'dep-held', number: 11, ...over }), ...s.deploys] })
      expect(btn('Watch deployment #11'), why).toBeTruthy()
      expect(text(), why).not.toContain('is waiting for confirmation in iii cloud')
      expect(
        deployButtons().every((b) => b.hasAttribute('disabled')),
        why,
      ).toBe(true)
    }
    // Elsewhere: a merge's `pr` with no worker marker, or a push whose commit is the shown check's (a push by hand,
    // which the worker would refuse to confirm as MAIN_MOVED): nothing to follow, Deploy is open, it says it replaces it.
    const elsewhere: Record<string, object> = {
      'a pr with no worker marker': { ...base, pr: 5 },
      "the shown check's commit (a push by hand)": { ...base, commit: { sha: s.check!.commit, message: 'm' } },
    }
    for (const [why, over] of Object.entries(elsewhere)) {
      await stage({ ...s, deploys: [runningOf(s, { id: 'dep-held', number: 11, ...over }), ...s.deploys] })
      expect(text(), why).toContain('Deployment #11 is waiting for confirmation in iii cloud')
      expect(text(), why).toContain('replaces it')
      expect(btn('Watch deployment #11'), why).toBeNull()
      const primary = deployButtons().find((b) => /^Deploy to dev/.test(b.textContent ?? ''))
      expect(primary?.hasAttribute('disabled'), why).toBe(false)
    }
  })

  it('the production name dialog locks when the check it was opened for stops being the ready one (another pane changed the source)', async () => {
    const s = B('deploy-passed')
    const prod = { ...s.project!, environment: { ...s.project!.environment!, production: true } }
    // Production deploys by pull request: the check's own, open and not behind.
    const open = { ...pr, state: 'OPEN' as const, head_sha: s.check!.commit, main_moved: false }
    const h = await stageLive({ ...s, project: prod, pr: open }, { 'iii-cloud::deploy': {} })
    await click(btn('Merge and deploy to dev…'))
    const dialog = () => el.querySelector('[role=dialog]')
    await type(dialog()?.querySelector('input') ?? null, 'dev')
    const go = () => [...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Merge and deploy')
    expect(go()?.hasAttribute('disabled')).toBe(false)
    await h.show({ ...s, project: prod, pr: open, check_stale: true })
    expect(go()?.hasAttribute('disabled')).toBe(true)
    expect(dialog()?.textContent).toContain('no longer the check that could deploy')
  })

  it('the production name dialog locks when a newer READY check arrives while it is open, with no other lock, and says to close it', async () => {
    const s = B('deploy-passed')
    const prod = { ...s.project!, environment: { ...s.project!.environment!, production: true } }
    // Production deploys by pull request: the check's own, open and not behind.
    const open = { ...pr, state: 'OPEN' as const, head_sha: s.check!.commit, main_moved: false }
    const h = await stage({ ...s, project: prod, pr: open }, { 'iii-cloud::deploy': {} })
    await click(btn('Merge and deploy to dev…'))
    const dialog = () => el.querySelector('[role=dialog]')
    await type(dialog()?.querySelector('input') ?? null, 'dev')
    const go = () => [...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Merge and deploy')
    expect(go()?.hasAttribute('disabled')).toBe(false)
    await fire(h, {
      kind: 'check',
      id: 'chk-newer-ready',
      terminal: true,
      summary: '',
      record: { ...s.check!, id: 'chk-newer-ready', checked_at: new Date(Date.now() + 60_000).toISOString() },
    } as ChangeEvent)
    expect(go()?.hasAttribute('disabled')).toBe(true)
    expect(dialog()?.textContent).toContain('The check changed while this was open. Close it and deploy the new one.')
  })

  it('on a replaced source the warnings offer no action of the old check', async () => {
    const s = B('setup-fixing-live')
    const h = await stageLive(s)
    const actions = () =>
      [...(pane()?.querySelectorAll('button') ?? [])].filter((b) =>
        /Skip for now|Undo|^Copy /.test(b.textContent ?? ''),
      )
    // The warnings' own actions are in the detail of their row.
    let seen = 0
    for (const r of foundRows().filter((x) => !x.hasAttribute('data-owner'))) {
      await click(r)
      seen += actions().length
    }
    expect(seen).toBeGreaterThan(0)
    await h.show({ ...s, check_stale: true })
    expect(foundRows()).toHaveLength(0)
    expect(pane()).toBeNull()
  })

  it('the header of a replaced check names the new source and the picked file, with no old commit count', async () => {
    const s = B('deploy-passed')
    const h = await stageLive(s)
    expect(text()).toContain('9c04e7f passed')
    hubOf(h.host).setPickedManifest(s.check!.environment_id, 'api/worker-compose.staging.yaml')
    await h.show({ ...s, check_stale: true })
    const sub = el.querySelector('.cl-pagehead .iii-cloud-cs-sub')?.textContent ?? ''
    expect(sub).toContain('api/worker-compose.staging.yaml')
    expect(sub).not.toMatch(/\d+ commits?/)
  })

  it('values saved after the check lock Deploy until a new check, and say why', async () => {
    // easy-ponto: two keys saved on the page after the check; Deploy stayed open and the deployment was cancelled at
    // validation (the plan reads which names are set). The worker says so by `check_values_changed`.
    const s = B('deploy-passed')
    await stage(s)
    expect(deployButtons().some((b) => !b.hasAttribute('disabled'))).toBe(true)
    expect(text()).not.toContain('Values changed after this check')
    await stage({ ...s, check_values_changed: true })
    expect(text()).toContain('Values changed after this check')
    expect(text()).toContain("iii cloud's plan reads them")
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
    expect(btn('Check again')).toBeTruthy()
  })

  it('a pick is used while there is no check or the shown one is stale, never for a current check', async () => {
    const s = B('deploy-passed')
    const h = await stage(s)
    const env = s.check!.environment_id
    await act(async () => hubOf(h.host).setPickedManifest(env, 'api/worker-compose-prod.yaml'))
    // The agent took the work to another file since: a later "check again" stays on the work's file.
    expect(retryPayload(h.host, { ...s, work_file: 'api/worker-compose-cloud.yaml' }).manifest).toBe(
      'api/worker-compose-cloud.yaml',
    )
    // The shown check is of the replaced source (the worker says so): the pick is what gets checked.
    expect(retryPayload(h.host, { ...s, check_stale: true }).manifest).toBe('api/worker-compose-prod.yaml')
    // While no check of the environment exists yet, the pick is what gets checked.
    expect(retryPayload(h.host, { ...s, check: null, work_file: null }).manifest).toBe('api/worker-compose-prod.yaml')
  })

  it("a stalled agent says why when the worker did: its question is the card's text and the environment card's", async () => {
    const why = 'The cloud refused the plan three checks in a row: ENV_FILE_MISSING.'
    const stalled = B('state-stalled')
    await stage({ ...stalled, agent: { ...stalled.agent!, question: why } })
    expect(region('Your agent')?.textContent).toContain(why)
    expect(region('Your agent')?.textContent).not.toContain('No progress for')
    await stage(stalled)
    expect(region('Your agent')?.textContent).toContain('No progress for')
  })

  it("the Ready footer says nothing is live when iii cloud's list only has failed rows, and a deployment it does not show when it may hide one", async () => {
    const s = { ...boards['deploy-review'].status, deploys: [] }
    const row = (status: string) => ({
      id: 'x1',
      number: 1,
      environment_id: DEV.id,
      type: 'push',
      status,
      current: false,
      commit: { sha: 'a'.repeat(40) },
      triggered_by: { user_id: null, api_key_id: null },
      created_at: new Date().toISOString(),
      finished_at: null,
    })
    const list = (deployments: object[], next_cursor: string | null = null) =>
      cloudAnswers({ [apiPath('/deployments', DEV.id)]: { deployments, next_cursor } })
    await stage(s, list([row('failed')]))
    expect((await confirmation())?.textContent).toContain('Nothing is live on dev yet.')
    // A replaced row never served (iii cloud replaces only a deployment that was waiting for confirmation).
    await stage(s, list([row('canceled'), row('replaced')]))
    expect((await confirmation())?.textContent).toContain('Nothing is live on dev yet.')
    await stage(s, list([row('failed'), row('ready')]))
    expect((await confirmation())?.textContent).toContain("serves a deployment iii cloud's list does not show")
    await stage(s, list([row('failed')], 'next-page'))
    expect((await confirmation())?.textContent).toContain("serves a deployment iii cloud's list does not show")
  })

  it('SOURCE_CHANGED (the worker refuses a check whose source was replaced) is shown with Check again, like MAIN_MOVED', async () => {
    const h = await stage(B('deploy-passed'), {
      'iii-cloud::deploy': () => Promise.reject(Object.assign(new Error('x'), { code: 'SOURCE_CHANGED' })),
    })
    await click(deployButtons().find((b) => /^Deploy to dev/.test(b.textContent ?? '')))
    await confirmDeploy()
    await flush()
    expect(text()).toContain('The source or the compose file changed after the check.')
    expect(btn('Check again')).toBeTruthy()
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
    await click(btn('Check again'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(true)
  })

  it('the primary Deploy reads the shared lock: it goes off when the worker stops answering', async () => {
    const s = B('deploy-passed')
    let down = false
    const h = await stage(() => {
      if (down) throw new Error('x')
      return s
    })
    const primary = () =>
      [...el.querySelectorAll('button:not(.iii-cloud-pipe-step)')].find((b) =>
        /^Deploy to dev/.test(b.textContent ?? ''),
      )
    expect(primary()?.hasAttribute('disabled')).toBe(false)
    down = true
    await act(async () => hubOf(h.host).refresh(true))
    expect(primary()?.hasAttribute('disabled')).toBe(true)
    expect(text()).toContain('out of date')
  })

  it('a source replaced by "Check <tip>" holds Deploy until another check exists, and folds the old check', async () => {
    const outdated = B('state-outdated')
    let cur: Status = outdated
    const h = await stage(() => cur, {
      // The worker marks the old check stale once it has moved the copy.
      'iii-cloud::project::use': () => {
        cur = { ...outdated, check_stale: true }
        return {}
      },
      'iii-cloud::check': () => Promise.reject(Object.assign(new Error('x'), { code: 'NO_COMMITS' })),
    })
    await click([...el.querySelectorAll('button')].find((b) => /^Check [0-9a-f]{7}$/.test(b.textContent ?? '')))
    await flush()
    expect(title()).toMatch(/^Check /)
    expect(
      [...el.querySelectorAll('button:not(.iii-cloud-pipe-step)')]
        .filter((b) => /^Deploy\b/.test(b.textContent ?? ''))
        .every((b) => b.hasAttribute('disabled')),
    ).toBe(true)
    // Nothing of the old check is offered: it says it is of the source you replaced, and asks for a new check.
    expect(region('What the check found')).toBeNull()
    expect(el.querySelector('ol.iii-cloud-pipe')).toBeNull()
    expect(text()).toContain('This check is of the source you replaced')
    // A check of the new source arrives: the worker no longer says stale.
    cur = { ...outdated, check: { ...outdated.check!, id: 'chk-new' }, check_stale: false }
    await act(async () => hubOf(h.host).refresh(true))
    expect(title()).toMatch(PASSED)
  })

  it("the confirmation names the deployment iii cloud says serves, not the worker's newest; none before the list is read", async () => {
    const s = { ...boards['deploy-review'].status, deploys: [live6, serving5] }
    const env = DEV.id
    const list = (id: string) => ({
      [apiPath('/deployments', env)]: {
        deployments: s.deploys.map((d) => ({
          id: d.id,
          number: d.number,
          environment_id: env,
          type: 'push',
          status: 'ready',
          current: d.id === id,
          commit: { sha: d.commit.sha },
          triggered_by: { user_id: null, api_key_id: null },
          created_at: d.created_at,
          finished_at: null,
        })),
      },
    })
    // The worker's newest ready deployment is #6; iii cloud says #5 serves (a rollback made in the console).
    const old = serving5
    await stage(s, cloudAnswers(list(old.id)))
    expect((await confirmation())?.textContent).toContain(
      `${s.project?.environment?.name} serves #${old.number} until the new deployment is live.`,
    )
    await stage(s, cloudAnswers({}))
    const bare = (await confirmation())?.textContent
    expect(bare).not.toMatch(/serves #\d+ until/)
    expect(bare).not.toContain('Nothing is live on')
  })
})

describe('the first-contact test', () => {
  it('a deploy of the commit that already serves says so in the confirmation', async () => {
    const base = boards['deploy-review'].status
    const same = { ...live6, commit: { ...live6.commit, sha: base.check!.commit } }
    const s = { ...base, deploys: [same] }
    const env = DEV.id
    const list = {
      [apiPath('/deployments', env)]: {
        deployments: [
          {
            id: same.id,
            number: same.number,
            environment_id: env,
            type: 'push',
            status: 'ready',
            current: true,
            commit: { sha: same.commit.sha },
            triggered_by: { user_id: null, api_key_id: null },
            created_at: same.created_at,
            finished_at: null,
          },
        ],
      },
    }
    await stage(s, cloudAnswers(list))
    await click(btn('Deploy again') ?? deployButton())
    await flush()
    expect(el.querySelector('[role=dialog]')?.textContent).toContain(
      `already serves ${base.check!.commit.slice(0, 7)} (#${same.number}): this deploys the same commit again.`,
    )
  })

  it('a check the page just asked for says it is starting, never the time of the check before it', async () => {
    const h = await stage(B('deploy-passed'))
    await act(async () => hubOf(h.host).checking(1))
    expect(text()).toContain('starting')
    expect(text()).not.toMatch(/started \d/)
  })
})

describe('the words', () => {
  it('no old word on any state of the check', async () => {
    for (const id of ['deploy-checking', 'deploy-problems', 'deploy-fixing', 'deploy-passed'] as const) {
      await stage(B(id))
      expect(text()).not.toMatch(/app file|Needs you|Worth a look|the run here|Superseded|Cancelled/)
    }
  })
})

describe('the check follows the canvas', () => {
  const noAgent = (s: Status) => ({ ...s, agent: null, handoff_brief: null })
  const primaries = () =>
    [...el.querySelectorAll('button[data-variant=primary]')].filter((b) => !b.hasAttribute('disabled'))

  describe('values have their own card: set, skip or carry on', () => {
    const base = noAgent(rcFixing)
    const answer =
      (items: typeof rcValues.items, over: Partial<typeof rcValues> = {}) =>
      () => ({
        ...rcValues,
        environment_id: base.project?.environment?.id,
        items,
        ...over,
      })
    const card = () => region('Secrets & variables')
    const names = (prefix: string, n: number, over = {}) =>
      Array.from({ length: n }, (_, i) => valueItem(`${prefix}_${i}`, { need: 'optional', suggestions: [], ...over }))
    const quiet = { ...base, check: { ...base.check!, problems: [] } }

    it('twenty optional unset names: counts only, no row anywhere, not "needs you"; Skip for now is one call, then Undo', async () => {
      let skipped = false
      const items = () => names('OPT', 20).map((i) => ({ ...i, skipped }))
      const h = await stage(
        {
          ...base,
          check: {
            ...base.check!,
            problems: rcVariables,
            run: { ...base.check!.run!, status: 'passed' as const, error: null },
          },
        },
        {
          'iii-cloud::values': () => answer(items())(),
          'iii-cloud::values::skip': () => {
            skipped = true
            return { environment_id: 'e', names: [] }
          },
        },
      )
      expect(card()?.textContent).toContain('20 optional, not set')
      expect(card()?.textContent).toContain('Optional ones can wait: you can deploy without them.')
      expect(text()).not.toContain('OPT_0')
      expect(text()).not.toContain('A variable defaults to empty')
      expect(youItems()).toHaveLength(0)
      expect(title() ?? '').not.toMatch(/need|to set/)
      await click(btn('Skip for now'))
      await flush()
      const calls = h.calls.filter((c) => c.id === 'iii-cloud::values::skip')
      expect(calls).toHaveLength(1)
      expect((calls[0].payload as { names: string[]; skip: boolean }).names).toHaveLength(20)
      expect(calls[0].payload).toMatchObject({ skip: true })
      expect(card()?.textContent).toContain('Nothing to set. 20 names skipped for now: test runs without them.')
      expect(btn('Undo')).toBeTruthy()
    })

    it('three required names: line 1 with the names, one thing for the person, Set values opens the editor on them', async () => {
      const items = names('REQ', 3, { need: 'required', default: null })
      await stage(quiet, { 'iii-cloud::values': answer(items) })
      expect(card()?.textContent).toContain("3 values iii cloud doesn't have yet")
      for (const i of items) expect(card()?.textContent).toContain(i.name)
      // Marked as what iii cloud needs, with no Skip for them.
      expect(card()?.textContent).toContain('iii cloud needs a value before it deploys test')
      expect(card()?.textContent).toContain('Set them, or leave them empty on purpose.')
      expect(btn('Skip for now')).toBeNull()
      expect(title()).toBe("3 values iii cloud doesn't have yet")
      expect(youItems()).toHaveLength(0)
      expect(btn('Set values')?.getAttribute('data-variant')).toBe('secondary')
      await click(btn('Set values'))
      const dialog = el.querySelector('[role=dialog]')?.textContent ?? ''
      for (const i of items) expect(dialog).toContain(i.name)
    })

    it('a session that cannot write: the buttons are off, with the sentence', async () => {
      await stage(quiet, { 'iii-cloud::values': answer(names('OPT', 2), { save: 'api_key' }) })
      expect((btn('Set values') as HTMLButtonElement).disabled).toBe(true)
      // A skip only writes the worker's own store: it stays on for an API key.
      expect((btn('Skip for now') as HTMLButtonElement).disabled).toBe(false)
      expect(card()?.textContent).toContain("An API key can't write secrets and variables.")
    })

    it('every name set: nothing to do, and the header link goes to the secrets page', async () => {
      const items = names('OK', 2).map((i) => ({ ...i, in_cloud: 'set' as const }))
      const h = await stage(quiet, { 'iii-cloud::values': answer(items) })
      expect(card()?.textContent).toContain('Every name api/worker-compose-prod.yaml reads is set.')
      expect(card()?.textContent).toContain('2 set')
      expect(btn('Set values')).toBeNull()
      await click(btn('All names'))
      expect(h.go).toHaveBeenCalledWith({ at: 'secrets', env: expect.any(String) })
    })

    it('a name set in iii cloud but missing here: its own line, to set or skip, never "every name is set"', async () => {
      const items = [valueItem('STRIPE_KEY', { need: 'required', default: null, in_cloud: 'set', here: 'unset' })]
      const h = await stage(quiet, {
        'iii-cloud::values': answer(items),
        'iii-cloud::values::skip': { environment_id: 'e', names: [] },
      })
      expect(card()?.textContent).toContain('1 name has no value for the run on this machine')
      expect(card()?.textContent).toContain('STRIPE_KEY')
      expect(card()?.textContent).toContain('skip them to run with an empty value')
      expect(card()?.textContent).not.toContain('Every name')
      // "Skip for now" is for the optional names only: here there are none, so it is absent.
      expect(btn('Skip for now')).toBeNull()
      await click(btn('Run without them here'))
      await flush()
      expect(h.calls.find((c) => c.id === 'iii-cloud::values::skip')?.payload).toMatchObject({
        names: ['STRIPE_KEY'],
        skip: true,
      })
      // then a check, which makes the title and the lock true again
      expect(h.calls.find((c) => c.id === 'iii-cloud::check')?.payload).toMatchObject({ from_page: true })
      // Only this machine lacks it: "Set values" has nothing to write, so the local way on stands in its place.
      expect(btn('Set values')).toBeNull()
    })

    it("the agent's own value problem (the database's) is the agent's, not a value to set, and the hand-off still sees it", async () => {
      const db = {
        ...rcVariables[0],
        id: 'p-db',
        code: 'SECRET_MISSING',
        severity: 'block' as const,
        owner: 'agent' as const,
        title: 'DATABASE_URL has no value',
      }
      const s = {
        ...base,
        check: { ...base.check!, problems: [db], run: { ...base.check!.run!, status: 'passed' as const, error: null } },
      }
      await stage(s)
      expect(title()).toBe('1 problem before test')
      expect(problemsText()).toContain('DATABASE_URL has no value')
      expect(openProblems(s).map((p) => p.id)).toEqual(['p-db'])
    })

    it('during a hand-off a value row of the brief is neither "fixed" nor shown, and the message counts it', async () => {
      const s = rcFixingHere
      const { rows, fixed } = checklist(s)
      expect(rows.some((r) => /SESSION_SECRET|LOG_LEVEL/.test(r.title))).toBe(false)
      expect(fixed).toBe(checklist(rcFixing).fixed)
      const agentOwned = openProblems(s).filter((p) => p.owner === 'agent').length
      expect(handoffMessage(s)).toContain(`fix the ${agentOwned} problem`)
      expect(openProblems(s, true).length).toBeGreaterThan(openProblems(s).length)
    })

    it('a required name can be left empty from the editor, and the dialog says what the check needs', async () => {
      const items = names('REQ', 1, { need: 'required', default: null })
      await stage(quiet, { 'iii-cloud::values': answer(items) })
      await click(btn('Set values'))
      const dialog = el.querySelector('[role=dialog]')
      expect([...(dialog?.querySelectorAll('option') ?? [])].map((o) => o.textContent)).toContain('Leave empty')
      expect(dialog?.textContent).toContain('The check needs 1 of the 1 names')
      expect(dialog?.textContent).not.toContain('The local run needs')
    })

    it('a name set in iii cloud and missing here is never written to iii cloud: no Replace, no typing, no Leave empty; the card skips it', async () => {
      const items = [
        valueItem('STRIPE_KEY', { need: 'optional', in_cloud: 'set', here: 'unset', updated_at: null }),
        valueItem('OTHER_OPT', { need: 'optional', suggestions: [] }),
      ]
      const h = await stage(quiet, {
        'iii-cloud::values': answer(items),
        'iii-cloud::values::save': { environment_id: 'e', results: [] },
        'iii-cloud::values::skip': { environment_id: 'e', names: [] },
      })
      await click(btn('Set values'))
      const dialog = el.querySelector('[role=dialog]')
      const row = dialog?.querySelector('[data-name="STRIPE_KEY"]')
      expect(row?.textContent).toContain('Set in iii cloud, missing on this machine')
      expect(row?.textContent).toContain('Add it to an env file of your folder (the run reads .env.')
      expect(row?.textContent).not.toMatch(/Replace|Leave empty|Type a value/)
      expect(row?.querySelector('input, textarea')).toBeNull()
      // Even choosing Leave empty for the other name and saving sends nothing about the local one.
      await click(byText('[role=dialog] button', 'Show'))
      await click(byText('[role=dialog] button', 'Show them'))
      const other = dialog?.querySelector('[data-name="OTHER_OPT"] select') as HTMLSelectElement
      await act(async () => {
        other.value = 'leave_empty'
        other.dispatchEvent(new Event('change', { bubbles: true }))
      })
      await click([...(dialog?.querySelectorAll('button') ?? [])].find((b) => /^Save/.test(b.textContent ?? '')))
      await flush()
      const saves = h.calls.filter((c) => c.id === 'iii-cloud::values::save')
      for (const c of saves) expect(JSON.stringify(c.payload)).not.toContain('STRIPE_KEY')
      // Skipping it is the card's: "Run without them here".
      expect(btn('Skip it here')).toBeNull()
      await click(btn('Run without them here'))
      expect(h.calls.find((c) => c.id === 'iii-cloud::values::skip')?.payload).toMatchObject({
        names: ['STRIPE_KEY'],
        skip: true,
      })
    })

    it('Skip for now skips only the optional names; once the local ones are skipped the title stops counting them', async () => {
      const local = names('LOC', 3, { need: 'required', default: null, in_cloud: 'set', here: 'unset' })
      const h = await stage(quiet, {
        'iii-cloud::values': answer([...local, ...names('OPT', 12)]),
        'iii-cloud::values::skip': { environment_id: 'e', names: [] },
      })
      await click(btn('Skip for now'))
      const sent = h.calls.find((c) => c.id === 'iii-cloud::values::skip')?.payload as { names: string[] }
      expect(sent.names).toHaveLength(12)
      expect(sent.names.some((n) => n.startsWith('LOC'))).toBe(false)
      const problem = {
        ...rcVariables[0],
        id: 'p-loc',
        code: 'LOCAL_VARIABLE_UNSET',
        source: 'check_here' as const,
        severity: 'block' as const,
        owner: 'person' as const,
        title: 'LOC_0 has no value here',
      }
      const s = { ...base, check: { ...base.check!, problems: [problem] } }
      await stage(s)
      expect(title()).toMatch(/no value for the run on this machine/)
      await stage({ ...s, skipped_values: ['LOC_0'] })
      expect(title() ?? '').not.toMatch(/no value for the run on this machine/)
    })

    it('when the local run failed the card never says "you can deploy without them", and a missing value explains the stop', async () => {
      // the application starts at `workers`: a missing value can explain a failure there
      const atWorkers = {
        ...quiet,
        check: {
          ...quiet.check!,
          run: { ...quiet.check!.run!, error: { ...quiet.check!.run!.error!, stage: 'workers' as const } },
        },
      }
      await stage(atWorkers, { 'iii-cloud::values': answer(names('OPT', 12)) })
      expect(card()?.textContent).not.toContain('Optional ones can wait')
      expect(card()?.textContent).toContain(
        "The local run failed. If the application needs one of the names above, set it: the run's last lines say which.",
      )
      expect(btn('Set values')).toBeTruthy()
      const problem = {
        ...rcVariables[0],
        id: 'p-loc2',
        code: 'LOCAL_VARIABLE_UNSET',
        source: 'check_here' as const,
        severity: 'block' as const,
        owner: 'person' as const,
        title: 'JWT_SECRET has no value here',
      }
      await stage({ ...base, check: { ...base.check!, problems: [problem] } })
      // The run's own stop would only offer "Run again"; the values card is where it is fixed.
      expect(text()).not.toContain('The local run stopped at')
    })

    it('a skipped value warning, or one on a ready check, is not "fixed" in a hand-off: the brief\'s own code drops it', async () => {
      const b = rcFixing.handoff_brief!
      const warn = (p: (typeof rcVariables)[number]) => ({
        code: p.code,
        owner: p.owner,
        title: p.title,
        file: p.file,
        line: p.line,
        detail: p.detail,
        fix: p.fix,
      })
      const withVars = {
        ...rcFixing,
        handoff_brief: { ...b, person_problems: [...b.person_problems, ...rcVariables.map(warn)] },
      }
      const base2 = checklist(rcFixing)
      // Skipped (info), and then gone from the open list altogether: the rows must not turn into "fixed" ones.
      const skippedAll = {
        ...withVars,
        check: {
          ...withVars.check!,
          problems: withVars.check!.problems.map((p) =>
            p.code === 'EMPTY_DEFAULT_VARIABLE' ? { ...p, skipped: true, severity: 'info' as const } : p,
          ),
        },
      }
      expect(checklist(skippedAll).fixed).toBe(base2.fixed)
      const ready = { ...withVars, check: { ...withVars.check!, ready: true } }
      expect(checklist(ready).rows.some((r) => r.title === rcVariables[0].title)).toBe(false)
    })

    it('a problem whose line shifted is still the same problem: neither fixed nor open twice', () => {
      const before = checklist(rcFixing)
      const shifted = {
        ...rcFixing,
        check: {
          ...rcFixing.check!,
          problems: rcFixing.check!.problems.map((p) => (p.line == null ? p : { ...p, line: p.line + 7 })),
        },
      }
      expect(rcFixing.check!.problems.some((p) => p.line != null)).toBe(true)
      const after = checklist(shifted)
      expect(after.fixed).toBe(before.fixed)
      expect(after.rows.map((r) => r.title).sort()).toEqual(before.rows.map((r) => r.title).sort())
    })

    it('the title counts what the card places: an outside-database ask, unreadable values, an ask for a name already set; the badge is the title number', async () => {
      // a. the person chose a database outside iii cloud and the agent asks for its URL
      const db = [
        valueItem('DATABASE_URL', {
          database: true,
          need: 'required',
          default: null,
          asked: { request_id: 'r9', description: 'The database is outside iii cloud.' },
          suggestions: [],
        }),
      ]
      await stage(quiet, { 'iii-cloud::values': answer(db) })
      expect(card()?.textContent).toContain('1 your agent asked for')
      expect(card()?.textContent).not.toContain('required by')
      expect(card()?.textContent).toContain('The database is outside iii cloud.')
      expect(youItems()).toHaveLength(0)
      expect(title()).toBe("1 value iii cloud doesn't have yet")
      expect(countOf('Secrets & variables')).toBe('1')
      // b. iii cloud's variables could not be read: nothing is known to be missing
      const unknown = names('REQ', 3, { need: 'required', default: null, in_cloud: 'unknown' as const })
      await stage(quiet, { 'iii-cloud::values': answer(unknown, { cloud: 'unreadable' }) })
      expect(card()?.textContent).toContain('could not be read')
      expect(title() ?? '').not.toMatch(/value iii cloud doesn't have yet/)
      // c. the agent asks for a name that is already set
      const p = B('deploy-problems')
      const asked = findings(p)
        .values.map((i) => i.secret ?? i.name)
        .filter((n): n is string => !!n)
      expect(asked.length).toBeGreaterThan(0)
      const set = asked.map((n) => valueItem(n, { in_cloud: 'set', suggestions: [] }))
      await stage(
        { ...p, check: { ...p.check!, problems: [] } },
        { 'iii-cloud::values': () => ({ ...rcValues, environment_id: p.project?.environment?.id, items: set }) },
      )
      expect(title() ?? '').not.toMatch(/to set/)
      // The badge counts the names that need the person; the optional ones have their own line.
      await stage(quiet, {
        'iii-cloud::values': answer([...names('REQ', 2, { need: 'required', default: null }), ...names('OPT', 5)]),
      })
      expect(countOf('Secrets & variables')).toBe('2')
      expect(card()?.textContent).toContain('5 optional, not set')
    })

    it('"Save N values and check again" asks for the check from the page', async () => {
      const items = [
        valueItem('FROM_FILE', {
          need: 'required',
          default: null,
          suggestions: [{ source: 'env_file', file: '.env', preselect: true, local: false }],
        }),
      ]
      const h = await stage(quiet, {
        'iii-cloud::values': answer(items),
        'iii-cloud::values::save': { environment_id: 'e', results: [{ name: 'FROM_FILE', ok: true }] },
      })
      await click(btn('Set values'))
      await click(
        [...el.querySelectorAll('[role=dialog] button')].find((b) =>
          /^Save \d+ and check again/.test(b.textContent ?? ''),
        ),
      )
      await flush()
      expect(h.calls.filter((c) => c.id === 'iii-cloud::check').at(-1)?.payload).toMatchObject({ from_page: true })
    })

    it("the worker's own text about the check is a note, not a question: 8 values stay the 8 values iii cloud lacks", async () => {
      const text8 = "Your agent's part is done for now. It waits for 8 values: set them in Secrets & variables."
      const agentNote = {
        ...rcFixing.agent!,
        state: 'waiting_for_you' as const,
        question: text8,
        question_source: 'check' as const,
      }
      const items = names('REQ', 8, { need: 'required', default: null })
      await stage({ ...quiet, agent: agentNote }, { 'iii-cloud::values': answer(items) })
      expect(title()).toBe("8 values iii cloud doesn't have yet")
      const t = region('Your agent')?.textContent ?? ''
      expect(t.split(text8).length - 1).toBe(1)
      expect(t).toContain('done for now')
      expect(t).not.toContain('waiting for your answer')
      // a real ask still counts as one more thing; no source: a problem-code prefix is the worker's text
      expect(agentAsks({ ...quiet, agent: { ...agentNote, question_source: 'agent' } })).toBe(true)
      const bare = { ...agentNote, question_source: undefined }
      expect(agentAsks({ ...quiet, agent: { ...bare, question: 'SECRET_MISSING: 8 values' } })).toBe(false)
      expect(agentAsks({ ...quiet, agent: { ...bare, question: 'Keep path://?' } })).toBe(true)
    })

    it('a run that failed at install says values are not the cause, and never "optional ones can wait"', async () => {
      const atRelease = {
        ...quiet,
        check: {
          ...quiet.check!,
          run: {
            ...quiet.check!.run!,
            error: { ...quiet.check!.run!.error!, stage: 'install' as const, code: 'INSTALL_FAILED' },
          },
        },
      }
      await stage(atRelease, { 'iii-cloud::values': answer(names('OPT', 4)) })
      expect(card()?.textContent).toContain('The local run failed at Frozen install; values are not the cause.')
      expect(card()?.textContent).not.toContain('If the application needs')
      expect(card()?.textContent).not.toContain('Optional ones can wait')
    })
    it("a run that failed at the release command may be a value, or the agent's", async () => {
      const atRelease = {
        ...quiet,
        check: {
          ...quiet.check!,
          run: {
            ...quiet.check!.run!,
            error: { ...quiet.check!.run!.error!, stage: 'release' as const, code: 'RELEASE_FAILED' },
          },
        },
      }
      await stage(atRelease, { 'iii-cloud::values': answer(names('OPT', 4)) })
      expect(card()?.textContent).toContain(
        "The local run failed at Release command. If that command reads one of the names above, set it; otherwise it is your agent's.",
      )
      expect(card()?.textContent).not.toContain('values are not the cause')
    })

    it('a secret iii cloud needs (SECRET_MISSING) is in its panel, marked, with no Skip, never a row of the problems; it is saved in place', async () => {
      const missing = {
        ...rcVariables[0],
        id: 'p-stripe',
        code: 'SECRET_MISSING',
        source: 'cloud_plan' as const,
        severity: 'block' as const,
        owner: 'person' as const,
        title: 'STRIPE_SECRET_KEY has no value',
      }
      const items = [valueItem('STRIPE_SECRET_KEY', { need: 'required', default: null, containers: ['billing'] })]
      const s = { ...quiet, check: { ...quiet.check!, problems: [missing] } }
      const h = await stage(s, {
        'iii-cloud::values': answer(items),
        'iii-cloud::values::save': { results: [{ name: 'STRIPE_SECRET_KEY', ok: true }] },
      })
      // Not a problem of the list: its own panel says what it is and that it cannot be skipped.
      expect(youItems()).toHaveLength(0)
      expect(problemsText()).not.toContain('STRIPE_SECRET_KEY')
      expect(title()).toBe("1 value iii cloud doesn't have yet")
      // The plan line is not green: iii cloud's own plan is blocked by that value.
      const planLine = lineOf("iii cloud's plan")
      expect(planLine?.textContent).toContain("Blocked: 1 value iii cloud doesn't have yet · in Secrets & variables")
      expect(planLine?.textContent).not.toContain('No problems')
      expect(planLine?.querySelector('[data-mark=bad]')).toBeTruthy()
      expect(card()?.textContent).toContain('STRIPE_SECRET_KEY has no value in test')
      expect(card()?.textContent).toContain('iii cloud needs a value before it deploys test')
      expect(card()?.textContent).toContain('Optional, except a secret iii cloud needs')
      expect(btn('Skip for now')).toBeNull()
      // The value is typed where it is asked for, and goes to `values::save`.
      expect(text()).toContain('Deploy to test: unlocks when')
      await type(card()?.querySelector('input[type=password]') ?? null, 'sk_live_x')
      await click(btn('Save'))
      await flush()
      expect(h.calls.find((c) => c.id === 'iii-cloud::values::save')?.payload).toMatchObject({
        items: [{ name: 'STRIPE_SECRET_KEY', from: 'typed', value: 'sk_live_x' }],
      })
      expect(h.calls.find((c) => c.id === 'iii-cloud::check')?.payload).toMatchObject({ from_page: true })
    })

    it('a value saved in iii cloud but not in the local .env says so, and the check still runs again', async () => {
      const missing = {
        ...rcVariables[0],
        id: 'p-stripe',
        code: 'SECRET_MISSING',
        source: 'cloud_plan' as const,
        severity: 'block' as const,
        owner: 'person' as const,
        title: 'STRIPE_SECRET_KEY has no value',
      }
      const items = [valueItem('STRIPE_SECRET_KEY', { need: 'required', default: null, containers: ['billing'] })]
      const h = await stage(
        { ...quiet, check: { ...quiet.check!, problems: [missing] } },
        {
          'iii-cloud::values': answer(items),
          'iii-cloud::values::save': {
            results: [{ name: 'STRIPE_SECRET_KEY', ok: true, error: { code: 'LOCAL_NOT_SAVED', message: 'tracked' } }],
          },
        },
      )
      await type(card()?.querySelector('input[type=password]') ?? null, 'sk_live_x')
      await click(btn('Save'))
      await flush()
      expect(text()).toContain("Saved in iii cloud. The .env of the local run couldn't be written")
      expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(true)
    })

    it('a mixed check lists the other problems unchanged', async () => {
      const others = base.check!.problems.filter((p) => !rcVariables.some((v) => v.id === p.id))
      await stage({ ...base, check: { ...base.check!, problems: [...others, ...rcVariables] } })
      const before = problemsText()
      await stage({ ...base, check: { ...base.check!, problems: others } })
      expect(problemsText()).toBe(before)
    })
  })

  it("the local run's rows are the canvas's words, with no command", async () => {
    await stage(B('deploy-checking'))
    // A run in progress: its stage shows its rows.
    await openStage('Local run')
    const t = pane()?.textContent ?? ''
    expect(t).toContain('Install exactly what the lock file says')
    expect(t).not.toMatch(/Frozen install|Build command|Compose up|--frozen-lockfile/)
  })

  it('"Check again" is said once and no warning panel has a primary action', async () => {
    await stage(B('state-stopped'))
    expect([...el.querySelectorAll('button')].filter((b) => b.textContent === 'Check again')).toHaveLength(1)
    for (const panel of el.querySelectorAll('[role=status]')) {
      expect(panel.querySelector('button[data-variant=primary]')).toBeNull()
    }
    // The one primary on the screen is the detail's own "Fix with your agent".
    for (const b of primaries()) expect(pane()?.contains(b)).toBe(true)
  })

  it('the grey Deploy says what it waits for under the header action, and the phone bar says the same', async () => {
    await stage(B('deploy-problems'))
    expect(el.querySelector('.iii-cloud-cs-reason')?.textContent).toMatch(
      /^Unlocks when the (problem|\d+ problems) under Locks Deploy (is|are) fixed$/,
    )
    await stage(B('deploy-problems'), {}, { narrow: true })
    expect(el.querySelector('.iii-cloud-cs-reason')?.textContent).toMatch(
      /^Unlocks when the (problem|\d+ problems) under Locks Deploy (is|are) fixed$/,
    )
  })

  it('a check that is running says Deploy unlocks when this check passes', async () => {
    await stage(B('deploy-checking'))
    expect(el.querySelector('.iii-cloud-cs-reason')?.textContent).toBe('Unlocks when this check passes')
  })

  it('ready: the commits are a link and the compose file plain mono in the facts card; the confirmation links the changes', async () => {
    await stage(B('deploy-review'))
    expect(btn('See changes')).toBeNull()
    const links = [...el.querySelectorAll('.iii-cloud-cs-facts a.iii-cloud-link')]
    expect(links[0] && linkText(links[0])).toBe("6 commits dev doesn't have")
    expect(links[0]?.getAttribute('href')).toContain('/compare/')
    // The compose file is plain mono in the card (the board's cell), not a link.
    expect(links).toHaveLength(1)
    expect(el.querySelector('.iii-cloud-cs-factfile .iii-cloud-mono')).toBeTruthy()
    expect(text()).not.toContain('Pinned to the plan')
    expect(el.querySelector('.iii-cloud-cs-reason')).toBeNull()
    const dialog = await confirmation()
    expect(linkText(dialog?.querySelector('a.iii-cloud-link') as Element)).toBe('See changes')
    expect(dialog?.textContent).toContain("6 commits dev doesn't have, 2 by your agent")
  })

  it('the row the agent is on spins; a row it has not taken does not', async () => {
    await stage(B('deploy-fixing'))
    expect(el.querySelector('.iii-cloud-cs-found .iii-ui-spin')).toBeTruthy()
    await stage(B('deploy-open-problem'))
    expect(el.querySelector('.iii-cloud-cs-found .iii-ui-spin')).toBeNull()
  })
})

describe('a branch another environment follows', () => {
  it("is a problem of the person's, said before Deploy is pressed", async () => {
    const r = B('deploy-review')
    const p0 = r.project as NonNullable<Status['project']>
    // dev follows the default branch, so a deploy moves it to its own branch; another environment already follows that.
    const env = { ...p0.environment!, branch: p0.default_branch! }
    const own = wayOf(r, env)
    const mine = { ...p0, environment: env, environments: p0.environments.map((e) => (e.id === env.id ? env : e)) }
    const target = own.way === 'assisted' && own.own ? own.own : 'x'
    const other = { ...p0.environments[0], id: 'e-other', name: 'staging', branch: target }
    const p = { ...mine, environments: [...mine.environments, other] }
    const s = { ...r, project: p }
    expect(wayOf(s, p.environment!)).toMatchObject({ way: 'assisted', taken: true })
    await stage(s)
    expect(title()).toBe('1 problem before dev')
    expect(youItems()).toHaveLength(1)
    expect(problemsText()).toContain('staging follows')
    expect(problemsText()).toContain('Deploy will refuse')
    // ...and Deploy is off, with the reason beside it, before it is pressed.
    expect((btn('Deploy to dev') ?? deployButton()) as HTMLButtonElement).toHaveProperty('disabled', true)
    expect(text()).toContain('Deploy will refuse: staging follows')
  })
})

describe('small things the review found', () => {
  it('a held deployment this page started says it waits for the person, not that it is going', () => {
    const r = B('deploy-review')
    const held = {
      ...live6,
      status: 'needs_action' as const,
      outcome: 'running' as const,
      check_id: 'chk-x',
      approved_by_worker: true,
    }
    const s = { ...r, deploys: [held, serving5] }
    expect(deployLockReason(s, DEV.id, { stale: false, sending: false })).toBe(
      'Deployment #6 waits for you: confirm or cancel it first.',
    )
  })

  it('the deploy lock says what a deploy-fix agent does: works, waits, stalls or asks', () => {
    const r = B('deploy-review')
    // The check is of the failed deployment's own commit: the only check a deploy-fix agent locks.
    const failed = {
      ...serving5,
      id: 'dep-f',
      number: 4,
      status: 'failed',
      outcome: 'failed',
      commit: { sha: r.check!.commit, message: null },
    } as Deploy
    const lock = (
      state: 'working' | 'waiting' | 'stalled' | 'waiting_for_you',
      deploys: Deploy[] = [failed, serving5],
    ) =>
      deployLockReason(
        {
          ...r,
          agent: { ...agent(state), kind: 'deploy_fix' as const, waiting_for: 'the deploy to end' },
          deploys,
        },
        DEV.id,
        { stale: false, sending: false },
      )
    // A failed deployment of another commit: the check is the agent's fix, nothing locks it.
    expect(lock('working', [{ ...failed, commit: { sha: 'f'.repeat(40), message: null } }, serving5])).toBeNull()
    expect(lock('working')).toContain('is fixing a failed deployment')
    expect(lock('waiting')).toContain('waits for the deploy to end')
    expect(lock('stalled')).toContain('stopped making progress')
    expect(lock('waiting_for_you')).toContain('asks about the fix')
    for (const st of ['waiting', 'stalled', 'waiting_for_you'] as const) expect(lock(st)).not.toContain('is fixing')
  })

  it("what the run left or rewrote is a quiet line with the worker's title and its detail, never a warning", async () => {
    const r = B('deploy-passed')
    const note = (code: string, title: string, detail: string) => ({
      ...rcVariables[0],
      id: `p-${code}`,
      code,
      file: null,
      line: null,
      source: 'check_here' as const,
      severity: 'info' as const,
      owner: 'none' as const,
      title,
      detail,
    })
    // The worker's real shapes: the count and the paths are in the detail, the title has no number.
    const left = note(
      'RUN_LEFT_FILES',
      'The local run left files changed in the worktree',
      "The local run left 2 files changed in the agent's copy; they do not count as uncommitted: pnpm-lock.yaml, tsconfig.tsbuildinfo. If one of them is your own edit, commit it. Before a rebase, merge or checkout, restore them; never commit them.",
    )
    const restored = note(
      'RUN_FILES_RESTORED',
      "The local run changed 3 files in the agent's copy; the copy is as it was before the run",
      'Put back: api/a.ts, api/b.ts. Moved: api/c.ts. The rewritten versions are kept in ~/.iii-cloud/run-leftovers.',
    )
    const withNotes = { ...r, check: { ...r.check!, problems: [...r.check!.problems, left, restored] } }
    await stage(withNotes)
    // Not warnings: nothing to show.
    expect(btn('Show them')).toBeNull()
    const lines = [...el.querySelectorAll('details.iii-cloud-cs-quiet')]
    expect(lines.map((l) => l.querySelector('summary')?.textContent)).toEqual([left.title, restored.title])
    expect(lines[0].textContent).toContain('pnpm-lock.yaml, tsconfig.tsbuildinfo')
    expect(lines[1].textContent).toContain('Put back: api/a.ts, api/b.ts. Moved: api/c.ts.')
    expect(lines[1].textContent).toContain('run-leftovers')
    await stage(r)
    expect(el.querySelector('details.iii-cloud-cs-quiet')).toBeNull()
  })

  it('a code the page has never heard of (RUN_COMMAND_NOT_IN_IMAGE) is an ordinary agent-owned row, counted', async () => {
    const mk = (id: string, over: object) => ({
      ...rcVariables[0],
      id,
      code: 'RUN_COMMAND_NOT_IN_IMAGE',
      file: null,
      line: null,
      source: 'check_here' as const,
      severity: 'block' as const,
      owner: 'agent' as const,
      title: 'release-control runs with bun, but its runtime is node',
      detail: 'The image has no bun binary.',
      fix: 'Run it with node, or use a runtime image that has bun.',
      ...over,
    })
    const w = { ...rcFixing, agent: null, handoff_brief: null }
    await stage({ ...w, check: { ...w.check!, problems: [mk('p-bun', {})] } })
    expect(title()).toBe('1 problem before test')
    const row = problemsText()
    expect(row).toContain('release-control runs with bun, but its runtime is node')
    expect(row).toContain('The image has no bun binary.')
    await stage({ ...w, check: { ...w.check!, problems: [mk('p-bun2', { detail: null })] } })
    // The check's own words for the fix are in the detail, plainly, above the one button to the agent.
    expect(problemsText()).toContain('Run it with node, or use a runtime image that has bun.')
  })

  it('the title is never empty, and a quiet note without a detail is a plain line', async () => {
    const note = {
      ...rcFixing.agent!,
      state: 'waiting_for_you' as const,
      question: "Your agent's part is done for now.",
      question_source: 'check' as const,
    }
    const w = { ...rcFixing, agent: note }
    await stage({ ...w, check: { ...w.check!, problems: [] } })
    expect((title() ?? '').length).toBeGreaterThan(0)
    const r = B('deploy-passed')
    const bare = {
      ...rcVariables[0],
      id: 'p-bare',
      code: 'RUN_LEFT_FILES',
      file: null,
      line: null,
      source: 'check_here' as const,
      severity: 'info' as const,
      owner: 'none' as const,
      title: 'The local run left files changed in the worktree',
      detail: null,
    }
    await stage({ ...r, check: { ...r.check!, problems: [...r.check!.problems, bare] } })
    expect(el.querySelector('details.iii-cloud-cs-quiet')).toBeNull()
    expect(el.querySelector('p.iii-cloud-cs-quiet')?.textContent).toBe(bare.title)
  })

  it('the worker\'s "Confirm the worktree folder in the chat" text with source "agent" is the person\'s step: counted and shown', async () => {
    const text = 'Confirm the worktree folder in the chat: the agent waits for your answer.'
    const ask = {
      ...rcFixing.agent!,
      state: 'waiting_for_you' as const,
      question: text,
      question_source: 'agent' as const,
    }
    const w = { ...rcFixing, agent: ask }
    const none = {
      ...w,
      check: { ...w.check!, problems: [], run: { ...w.check!.run!, status: 'passed' as const, error: null } },
    }
    await stage(none, {}, { openScreen: vi.fn() })
    expect(title()).toBe('Your agent asks you one thing')
    expect(region('Your agent')?.textContent).toContain(text)
    expect(region('Your agent')?.textContent).toContain('Asks you')
    // Its question is the bar's, with the way to answer it; the problems list has no row for it.
    expect(btn('Open full chat')).toBeTruthy()
    expect(el.querySelectorAll('li.iii-cloud-cs-prow')).toHaveLength(0)
  })

  it('a plan that could not be read is said where the plan is, with Check again, and the agent does not start on it', async () => {
    const r = B('deploy-problems')
    const partial = {
      ...r,
      agent: null,
      handoff_brief: null,
      check: {
        ...r.check!,
        plan: {
          ...r.check!.plan,
          status: 'unavailable' as const,
          error: { code: 'CLOUD_ERROR', message: 'iii cloud answered 503', status: 503 },
        },
      },
    }
    const h = await stage(partial)
    // Said in the plan's line, open: what happened in its sub, the way on in its foot.
    expect(lineOf("iii cloud's plan").textContent).toContain('Could not be read: iii cloud had a problem')
    await openStage("iii cloud's plan")
    const foot = el.querySelector('.iii-cloud-cs-lfoot')
    expect(foot?.textContent).toContain('iii cloud had a problem. Try again in a moment.')
    expect([...(foot?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toEqual(['Check again'])
    // the first-time flow: a check that ends with agent problems but no plan does not start the agent
    await act(async () => hubOf(h.host).checking(1))
    await act(async () => hubOf(h.host).checking(-1))
    const ended = { ...partial.check, id: 'chk-partial' }
    await fire(h, { kind: 'check', id: 'chk-partial', terminal: true, summary: '', record: ended } as ChangeEvent)
    await flush()
    expect(handoffs(h)).toHaveLength(0)
  })

  it('a plan refused as "not signed in" on a connected page is a read that failed: check again, not sign in', async () => {
    const r = B('deploy-problems')
    const error = { code: 'NOT_CONNECTED', message: 'You are not signed in to iii cloud. Sign in again.', status: 401 }
    await stage({
      ...r,
      agent: null,
      handoff_brief: null,
      check: { ...r.check!, plan: { ...r.check!.plan, status: 'unavailable' as const, error } },
    } as Status)
    await openStage("iii cloud's plan")
    const foot = el.querySelector('.iii-cloud-cs-lfoot')?.textContent
    expect(foot).toContain("iii cloud didn't take this session just now. Check again in a moment.")
    expect(foot).not.toContain('sign in again')
  })

  it('a plan that fails for a lasting reason says the worker\'s sentence and what helps, never "in a moment"; signed out, only the sign-in stop', async () => {
    const r = B('deploy-problems')
    const plan = (error: WorkerError) => ({
      ...r,
      agent: null,
      handoff_brief: null,
      check: { ...r.check!, plan: { ...r.check!.plan, status: 'unavailable' as const, error } },
    })
    const planStop = () => el.querySelector('.iii-cloud-cs-lfoot')
    await stage(plan({ code: 'NOT_FOUND', message: 'No such environment in iii cloud.', status: 404 }))
    await openStage("iii cloud's plan")
    expect(planStop()?.textContent).toContain("iii cloud can't find that")
    expect(planStop()?.textContent).not.toContain('in a moment')
    // signed out: the sign-in is the only word, in the plan's line
    const out = plan({ code: 'SIGN_IN_REQUIRED', message: 'You need to sign in to iii cloud again.', status: 401 })
    await stage({ ...out, connection: { ...out.connection, status: 'expired' as const } })
    await openStage("iii cloud's plan")
    expect(el.querySelectorAll('.iii-cloud-cs-lfoot')).toHaveLength(1)
    expect(planStop()?.textContent).toContain('sign in again')
    expect(planStop()?.textContent).not.toContain('in a moment')
    expect(text()).toContain('Your iii cloud sign-in expired')
  })

  it('a worker message without an end mark gets one, and a 4xx that will not pass is lasting except 408 and 429', async () => {
    const r = B('deploy-problems')
    const plan = (error: WorkerError) =>
      ({
        ...r,
        agent: null,
        handoff_brief: null,
        check: { ...r.check!, plan: { ...r.check!.plan, status: 'unavailable' as const, error } },
      }) as Status
    const planStop = () => el.querySelector('.iii-cloud-cs-lfoot')
    // the worker's real strings: no period, and "{message} ({code})"
    await stage(plan({ code: 'CLOUD_ERROR', message: 'Environment name is invalid (VALIDATION)', status: 422 }))
    await openStage("iii cloud's plan")
    expect(planStop()?.textContent).toContain('Environment name is invalid.')
    expect(planStop()?.textContent).not.toContain('in a moment')
    await stage(plan({ code: 'CLOUD_ERROR', message: 'Too many requests', status: 429 }))
    await openStage("iii cloud's plan")
    expect(planStop()?.textContent).toContain('Too many requests. Check again in a moment.')
    await stage(plan({ code: 'CLOUD_ERROR', message: 'iii cloud answered 408', status: 408 }))
    await openStage("iii cloud's plan")
    expect(planStop()?.textContent).toContain('in a moment')
  })

  it('the held dot is not shown on the record of that same deployment', () => {
    const r = B('deploy-review')
    const held = { ...live6, status: 'needs_action' as const, outcome: 'running' as const, check_id: 'chk-x' }
    const s = { ...r, deploys: [held, serving5] }
    expect(waitingElsewhere(s, { at: 'env', env: DEV.id })).toBe(false)
    expect(waitingElsewhere(s, { at: 'secrets', env: DEV.id })).toBe(true)
    expect(waitingElsewhere(s, { at: 'env', env: DEV.id, deploy: held.id })).toBe(false)
  })

  it('templates and public keys are not secrets', () => {
    for (const f of ['.env.production.example', 'api/.env.local.sample', 'id_rsa.pub', '.env.example'])
      expect(secretLike(f), f).toBe(false)
    for (const f of ['.env', '.env.production', 'api/.env.local', 'id_rsa', 'deploy.key'])
      expect(secretLike(f), f).toBe(true)
  })
})

describe('an agent that ended its turn observing', () => {
  const AWAITED = 'test environment values/deploy'
  // A failed run is itself one more thing for the agent: these tests want nothing open for it.
  const passedRun = (st: Status) => ({
    ...st,
    check: { ...st.check!, run: { ...st.check!.run!, status: 'passed' as const, error: null } },
  })
  const waiting = (none = false) => {
    const w = { ...rcFixing, agent: { ...rcFixing.agent!, state: 'waiting' as const, waiting_for: AWAITED } }
    return none ? { ...w, check: { ...w.check!, problems: [] } } : w
  }

  it('is not "working": its bar says it waits, and for how long', async () => {
    await stage(waiting())
    expect(title()).not.toMatch(/is fixing|checking its fix/)
    const note = region('Your agent')?.textContent ?? ''
    expect(note).toContain(`Your agent waits: "${AWAITED}"`)
    expect(note).toMatch(/waiting \d+ min/)
    expect(note).not.toMatch(/working \d+ min/)
    expect(note).not.toContain('is fixing')
  })

  it('with nothing for it to fix: "Your agent waits for …"', async () => {
    await stage(passedRun(waiting(true)))
    expect(region('Your agent')?.textContent).toContain(`Your agent waits: "${AWAITED}"`)
    expect(region('Your agent')?.textContent).toMatch(/waiting \d+ min/)
  })

  it('offers the next step beside the sentence: Open chat as a button, with one line', async () => {
    const openScreen = vi.fn()
    await stage(waiting(), {}, { openScreen })
    const t = region('Your agent')?.textContent ?? ''
    expect(t).toContain('Your agent is not working on this. Tell it in the chat, or check again.')
    const open = [...el.querySelectorAll('button')].filter((b) => b.textContent === 'Open full chat')
    expect(open).toHaveLength(1)
    await click(open[0])
    expect(openScreen).toHaveBeenCalled()
    // A working agent has no such line.
    await stage({ ...rcFixing, agent: { ...rcFixing.agent!, state: 'working' as const } }, {}, { openScreen })
    expect(region('Your agent')?.textContent).not.toContain('is not working on this')
  })

  it("the run's stop shows the last meaningful lines, not blanks or separators, six at most", async () => {
    const w = waiting(true)
    const log = [
      '',
      '-----',
      ...Array.from({ length: 8 }, (_, i) => `line ${i}`),
      'JWT_SECRET is empty',
      'REDIS_URL is not set',
      '=====',
      '',
    ]
    await stage({ ...w, check: { ...w.check!, run: { ...w.check!.run!, log_tail: log } } })
    // The last lines are in the local run's line, open.
    const t = el.querySelector('[data-terminal]')?.textContent ?? ''
    expect(t).toContain('JWT_SECRET is empty')
    expect(t).toContain('REDIS_URL is not set')
    expect(t).not.toContain('-----')
    expect(t).not.toContain('=====')
    expect(t).not.toContain('line 0')
    expect((t.match(/line \d/g) ?? []).length + 2).toBeLessThanOrEqual(6)
  })

  it('a stalled agent is not "fixing", and one with a question is something that needs the person', async () => {
    const st = { ...rcFixing, agent: { ...rcFixing.agent!, state: 'stalled' as const, question: null } }
    await stage(st)
    expect(region('Your agent')?.textContent).toContain('Your agent stopped making progress')
    expect(title()).not.toMatch(/is fixing/)
    expect(region('Your agent')?.textContent).not.toMatch(/working \d+ min/)
    expect(region('Your agent')?.textContent).toContain('No progress for')
    const q = {
      ...rcFixing,
      agent: { ...rcFixing.agent!, state: 'waiting_for_you' as const, question: 'Keep path://?' },
    }
    await stage(q)
    expect(title()).toMatch(/your agent asks you one thing$/)
    expect(title()).not.toMatch(/is fixing/)
    expect(region('Your agent')?.textContent).toContain('Asks you')
    expect(region('Your agent')?.textContent).toContain('Keep path://?')
    expect(region('Your agent')?.textContent).not.toMatch(/working \d+ min/)
  })

  it("the line follows what the agent waits for: a running check goes on by itself, a missing value is the values card's, no chat means check again", async () => {
    const openScreen = vi.fn()
    const w = waiting()
    // a. a check is running: the observer fires by itself
    await stage(
      { ...w, check: { ...w.check!, run: { ...w.check!.run!, status: 'running' as const } } },
      {},
      { openScreen },
    )
    expect(region('Your agent')?.textContent).toContain('Your agent goes on when the check ends.')
    expect(region('Your agent')?.textContent).not.toContain('Tell it in the chat')
    // b. nothing open for the agent, the run failed on the person's own value
    const value = {
      ...rcVariables[0],
      id: 'p-own',
      code: 'LOCAL_VARIABLE_UNSET',
      source: 'check_here' as const,
      severity: 'block' as const,
      owner: 'person' as const,
      title: 'JWT_SECRET has no value here',
    }
    const none = waiting(true)
    await stage({ ...none, check: { ...none.check!, problems: [value] } }, {}, { openScreen })
    expect(region('Your agent')?.textContent).toContain(
      'The local run failed, and values are still missing: set them in Secrets & variables below, then check again.',
    )
    // c. no chat session: "Check again" alone
    await stage({ ...w, agent: { ...w.agent!, session_id: null } }, {}, { openScreen })
    expect(region('Your agent')?.textContent).toContain('Your agent is not working on this: check again.')
    expect(btn('Open chat')).toBeNull()
    // no activity time: no invented number
    await stage({ ...w, agent: { ...w.agent!, last_activity_at: null } })
    expect(region('Your agent')?.textContent).toMatch(/waits: "test environment/)
    expect(region('Your agent')?.textContent).not.toMatch(/waiting \d+ min/)
  })

  it('the worker\'s own observer texts read "waits for …", a long label is cut at 80 characters', async () => {
    const w = passedRun(waiting(true))
    const barTitle = () => region('Your agent')?.querySelector('.iii-cloud-mini-note > span')?.textContent
    await stage({ ...w, agent: { ...w.agent!, waiting_for: 'the check to end' } })
    expect(barTitle()).toBe('Your agent waits for the check to end')
    await stage({ ...w, agent: { ...w.agent!, waiting_for: 'x'.repeat(200) } })
    expect(barTitle()?.length).toBeLessThan(130)
    expect(barTitle()).toContain('…')
  })

  it("the values card names the run's lines only where they are on screen", async () => {
    const base = waiting(true)
    const value = {
      ...rcVariables[0],
      id: 'p-v',
      code: 'LOCAL_VARIABLE_UNSET',
      source: 'check_here' as const,
      severity: 'block' as const,
      owner: 'person' as const,
      title: 'JWT_SECRET has no value here',
    }
    const items = [
      valueItem('JWT_SECRET', { need: 'required', default: null, suggestions: [] }),
      valueItem('OPT_ONE', { suggestions: [] }),
    ]
    const answers = {
      'iii-cloud::values': () => ({ ...rcValues, environment_id: base.project?.environment?.id, items }),
    }
    const err = { ...base.check!.run!.error!, stage: 'workers' as const }
    const s = {
      ...base,
      agent: null,
      check: { ...base.check!, problems: [value], run: { ...base.check!.run!, error: err } },
    }
    // the local run's line opens by itself when it failed: its last lines are on screen
    await stage(s, answers)
    expect(region('Secrets & variables')?.textContent).toContain("the run's last lines say which.")
  })

  it('a stalled agent is not told it goes on by itself, says no minutes it cannot know, and names the chat only when one opens', async () => {
    const openScreen = vi.fn()
    const st = { ...rcFixing, agent: { ...rcFixing.agent!, state: 'stalled' as const, question: null } }
    // a check running: a stalled agent has no observer, so no "goes on"
    await stage(
      { ...st, check: { ...st.check!, run: { ...st.check!.run!, status: 'running' as const } } },
      {},
      { openScreen },
    )
    expect(region('Your agent')?.textContent).not.toContain('goes on when the check ends')
    expect(region('Your agent')?.textContent).toContain('open its chat, or stop it')
    // no activity time: no number
    await stage({ ...st, agent: { ...st.agent!, last_activity_at: null } }, {}, { openScreen })
    expect(region('Your agent')?.textContent).toContain('No progress. It may be stuck')
    expect(region('Your agent')?.textContent).not.toMatch(/No progress for/)
    // no chat to open: the card does not send the person there
    await stage({ ...st, agent: { ...st.agent!, session_id: null } })
    expect(region('Your agent')?.textContent).toContain('stop it, or check again')
    expect(region('Your agent')?.textContent).not.toContain('open its chat')
  })

  it('a question stays on screen on a ready check', async () => {
    const r = B('deploy-passed')
    const asking = { ...agent('waiting_for_you'), question: 'Keep path:// for http and storage?' }
    await stage({ ...r, agent: asking })
    expect(title()).toMatch(PASSED)
    expect(region('Your agent')?.textContent).toContain('Keep path:// for http and storage?')
  })
})

describe("the run's last lines", () => {
  it('start at the failure line even when a stack trace comes after, and see through prefixes, colours and box rules', () => {
    const log = [
      '[api] ────────────────',
      '[api] \u001b[31mInvalid environment variables:\u001b[0m',
      '[api]   JWT_SECRET: required',
      '[api]   REDIS_URL: required',
      ...Array.from({ length: 8 }, (_, i) => `    at frame${i} (file.js:${i})`),
      '',
      'Node.js v20.1.0',
      '[31m',
    ]
    const tail = runTail(log)
    expect(tail.length).toBeLessThanOrEqual(6)
    expect(tail.join('\n')).toContain('Invalid environment variables:')
    expect(tail.join('\n')).toContain('JWT_SECRET: required')
    expect(tail).toHaveLength(6)
    // the prefix stays in what is shown; a box rule and a codes-only line are not lines
    expect(tail[0]).toMatch(/^\[api\] /)
    expect(tail.some((l) => l.includes('────') || l.trim() === '[31m')).toBe(false)
  })

  const P = '[worker-release-control] '
  const real = (vars: string[]) => [
    `${P}────────────`,
    `${P}Invalid environment variables:`,
    ...vars.map((v) => `${P}  ${v}: required`),
    `${P}────────────`,
    '',
    `${P}Exiting with error code 1`,
    '!! Workers failed: release-control',
  ]
  const noise = [
    ...Array.from({ length: 10 }, (_, i) => `${P}step ${i}`),
    'WARN missing peer dependency react@18',
    'Registering error handlers',
    'WARN a required option was ignored',
    ...Array.from({ length: 17 }, (_, i) => `${P}more ${i}`),
  ]

  it('the real tail after thirty noisy lines keeps the message and the names', () => {
    const tail = runTail([...noise, ...real(['JWT_SECRET', 'REDIS_URL'])])
    expect(tail.join('\n')).toContain('Invalid environment variables:')
    expect(tail.join('\n')).toContain('JWT_SECRET: required')
    expect(tail.join('\n')).toContain('Exiting with error code 1')
    expect(tail.length).toBeLessThanOrEqual(6)
  })

  it('print, then throw: the line that names the variable survives the stack trace', () => {
    const log = [
      "❌ Invalid environment variables: { JWT_SECRET: [ 'Required' ] }",
      '/app/node_modules/@t3-oss/env-core/dist/index.mjs:30',
      'throw new Error("Invalid environment variables");',
      '^',
      'Error: Invalid environment variables',
      ...Array.from({ length: 6 }, (_, i) => `    at frame${i} (file.js:${i})`),
      'Node.js v20.18.0',
      '!! Workers failed: release-control',
    ]
    expect(runTail(log)[0]).toContain('JWT_SECRET')
    // a name from the values read counts as naming a variable too
    const lower = runTail(
      [
        'Invalid value for jwt_secret',
        'x',
        'throw new Error("boom")',
        ...Array.from({ length: 6 }, (_, i) => `at f${i}`),
        'Node',
        'done',
      ],
      6,
      ['jwt_secret'],
    )
    expect(lower[0]).toContain('jwt_secret')
    // a name matches as a whole word: `port` is not in "report"
    const t = runTail(
      [
        'Invalid value for port',
        'throw new Error("x")',
        'the report failed: error',
        ...Array.from({ length: 6 }, (_, i) => `at f${i}`),
        'Node',
        'done',
      ],
      6,
      ['port'],
    )
    expect(t[0]).toContain('Invalid value for port')
  })

  it('no matching line: the last six', () => {
    const tail = runTail(Array.from({ length: 12 }, (_, i) => `plain ${i}`))
    expect(tail).toEqual(Array.from({ length: 6 }, (_, i) => `plain ${i + 6}`))
  })

  it("a worker that did not connect: its own lines say why, not the compose file's progress", () => {
    const log = [
      "container 'mcp-server' failed and is not required: the project is up without it",
      'up: 54 of 55 changed in 7.1s',
      '✗ Containers Running (54/55) (0ms)',
      '[mcp-server] 2026-11-30T16:37:42Z  INFO iii_helpers::observability::telemetry: OpenTelemetry initialized',
      '[mcp-server] 2026-11-30T16:37:42Z  INFO iii_sdk::iii: iii connected address=ws://127.0.0.1:49200',
      '[mcp-server] 2026-11-30T16:37:42Z  INFO iii_helpers::observability::telemetry::connection: Connected to engine WebSocket',
      '[mcp-server] 2026-11-30T16:37:42Z  INFO mcp_server: rbac check passed',
      "[mcp-server] mcp-server: refusing to serve /mcp: could not read http::status (FORBIDDEN: function 'http::status' not allowed)",
      '[mcp-server]   Fix: let mcp-server read http::status (rbac-proxy must expose it), with the http',
      '[mcp-server]   worker bound to 127.0.0.1. To serve without knowing:',
      '[mcp-server]     III_MCP_DANGEROUSLY_ALLOW_PUBLIC_HTTP=true',
      '!! Workers failed: WORKERS_NOT_READY: 54 of 55 workers connected. Did not connect: mcp-server.',
    ]
    const names = notConnected({ message: '54 of 55 workers connected. Did not connect: mcp-server.' })
    expect(names).toEqual(['mcp-server'])
    const tail = runTail(log, 6, names)
    expect(tail[0]).toBe(log[7])
    expect(tail.at(-1)).toBe(log[10])
    expect(tail.join('\n')).not.toContain('not required')
  })

  it('a colour code without its escape character is not shown', () => {
    const tail = runTail(['[31mInvalid environment variables:[0m', 'X_KEY: required'])
    expect(tail.join('\n')).toBe('Invalid environment variables:\nX_KEY: required')
  })

  it('an agent that works still says it works', async () => {
    await stage({ ...rcFixing, agent: { ...rcFixing.agent!, state: 'working' as const } })
    expect(region('Your agent')?.textContent).toMatch(/Working· \d+ min.*Read the check/)
  })
})

describe("a local run that failed at the release stage is the agent's to fix", () => {
  const note = {
    ...rcFixing.agent!,
    state: 'waiting_for_you' as const,
    question: 'Your agent stopped before running it here like the cloud.',
    question_source: 'check' as const,
  }
  const release = (agent: typeof note | NonNullable<Status['agent']>) => {
    const r = rcFixing.check!
    return {
      ...rcFixing,
      agent,
      check: {
        ...r,
        problems: [],
        run: {
          ...r.run!,
          error: { stage: 'release' as const, code: 'RELEASE_FAILED', message: 'pnpm db:migrate exited 1' },
        },
      },
    } as Status
  }
  // The run's trouble is the foot of its line, in the check.
  /** The screen with the local run's stage open: its stop is the stage's own foot. */
  const stageRun = async (...args: Parameters<typeof stage>) => {
    const h = await stage(...args)
    if (stageCard('Local run')) await openStage('Local run')
    return h
  }
  const stop = () => el.querySelector('.iii-cloud-cs-lfoot[data-for=run]')

  it("with Deploy open, the agent's failed run and its question are not problems before the environment", async () => {
    // iii cloud's plan is clean; only the local run failed (the agent's), and the agent asks the person something.
    const st = release({ ...note, question: 'Keep MCP private?', question_source: 'agent' as const })
    const clean = {
      ...st,
      check: { ...st.check!, deployable: true, plan: { ...st.check!.plan, status: 'clean' as const } },
    }
    await stageRun(clean)
    expect(title()).not.toContain('problem')
    expect(title()).toContain("iii cloud's plan accepts")
    expect(title()).toContain('your agent asks you one thing')
  })

  it("the failed stage says its sentence once, under the stage in plain type; the foot doesn't repeat it", async () => {
    const st = release(note)
    const run = st.check!.run!
    const stages = run.stages.map((x) =>
      x.name === 'release' ? { ...x, status: 'failed' as const, detail: 'pnpm db:migrate exited 1' } : x,
    )
    await stageRun({ ...st, check: { ...st.check!, run: { ...run, stages } } })
    // Once in the run's line (the list's row sums it up apart); never inside the stage's name as code.
    const said = [...el.querySelectorAll('.iii-cloud-cs-row .iii-cloud-cs-detail')].filter(
      (d) => d.textContent === 'pnpm db:migrate exited 1',
    )
    expect(said).toHaveLength(1)
    expect(stop()?.textContent).not.toContain('pnpm db:migrate exited 1')
  })

  it("the title doesn't count it (a failed run never locks Deploy), the stop offers the agent first, and Run again stays second", async () => {
    const openScreen = vi.fn()
    const reused = (sent: boolean) => ({
      'iii-cloud::handoff': { id: 'ho-d', marker: '[m]', reused: true, sent, session_id: 'sess-1' },
    })
    const h = await stageRun(release(note), reused(true), { openScreen })
    expect(title()).not.toMatch(/problem/)
    // the fifth run's screen: its part is done, no problem rows from the check, a run failed at release
    expect(region('Your agent')?.textContent).toContain("Your agent's part is done")
    expect(region('Your agent')?.textContent).toContain('Your agent stopped before running it here like the cloud.')
    const buttons = [...(stop()?.querySelectorAll('button') ?? [])].map((b) => b.textContent)
    expect(buttons).toEqual(['Fix with your agent', 'Run again'])
    // The agent waits in its chat: the button calls the worker, which sends what failed into that chat, then the chat opens.
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(openScreen).toHaveBeenCalled()
    expect(handoffs(h)).toHaveLength(1)
    expect(handoffs(h)[0]).toMatchObject({ payload: { kind: 'ready' } })
    // The agent window says it went; the stop carries no second sentence.
    expect(stop()?.textContent).not.toContain("Sent to your agent's chat.")
    // The worker could not put it in: the chat opens and the person is told to tell it.
    const openScreen2 = vi.fn()
    await stageRun(release(note), reused(false), { openScreen: openScreen2 })
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(openScreen2).toHaveBeenCalled()
    expect(stop()?.textContent).toContain('Tell it in the chat.')
    expect(stop()?.textContent).not.toContain("Sent to your agent's chat.")
    // No agent at all: the same button sends the hand-off.
    const h2 = await stageRun({ ...release(note), agent: null, handoff_brief: null }, marker)
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(handoffs(h2)).toHaveLength(1)
    // one row for the list, and not a second "Fix with your agent" beside the foot's
    expect(problemsText()).toContain('The local run stopped at Release')
    // The header's primary is the stop's first way on; the stop keeps its own button.
    expect([...el.querySelectorAll('button')].filter((b) => b.textContent === 'Fix with your agent')).toHaveLength(2)
  })

  const owned = (
    owner: 'agent' | 'person' | 'interrupted' | 'replaced',
    over: object = {},
    withheld = false,
    problems: object[] = [],
  ) => {
    const st = release(note)
    return {
      ...st,
      check: {
        ...st.check!,
        problems,
        run: { ...st.check!.run!, error: { ...st.check!.run!.error!, owner, withheld, ...over } },
      },
    } as Status
  }
  const buttonsOf = () => [...(stop()?.querySelectorAll('button') ?? [])].map((b) => b.textContent)

  it("the worker's owner decides: agent offers the agent, and the run is not counted as locking Deploy", async () => {
    const h = await stageRun(owned('agent'), {
      'iii-cloud::handoff': { id: 'ho-d', marker: '[m]', reused: true, sent: true, session_id: 'sess-1' },
    })
    expect(title()).not.toMatch(/problem/)
    expect(buttonsOf()).toEqual(['Fix with your agent', 'Run again'])
    expect(stop()?.textContent).toContain(PRESS.other)
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(handoffs(h)[0].payload).toMatchObject({ pressed: true, problem_ids: ['local_run'] })
  })

  it('the button of the failed run names the pull request when the environment is production', async () => {
    const st = owned('agent')
    await stageRun(withProduction(st, st.check!.environment_id, true))
    expect(stop()?.textContent).toContain(PRESS.production)
  })

  it('the button of the failed run says that the agent of "Do it for me" gets it, while that one waits', async () => {
    const st = owned('agent')
    const env = st.check!.environment_id
    const name = st.project!.environments.find((e) => e.id === env)!.name
    await stageRun(withAuto(st, env, 'waiting'))
    expect(buttonsOf()).toContain('Fix with your agent')
    expect(stop()?.textContent).toContain(TO_AUTO.other(name))
    expect(stop()?.textContent).not.toContain('Nothing goes live')
  })

  it('the button of the failed run leads to the message of "Do it for me" while it is not sent (D-119)', async () => {
    const st = owned('agent')
    const h = await stageRun(withUnsentAuto(st, st.check!.environment_id))
    expect(buttonsOf()).toEqual(['Open chat', 'Run again'])
    expect(stop()?.textContent).toContain('The message is in the chat. Send it to start your agent.')
    expect(stop()?.textContent).not.toMatch(/already working|is on it|without asking/)
    expect(handoffs(h)).toHaveLength(0)
  })

  it("person: a tool missing on this machine is the person's, no count; the agent can still be asked about it", async () => {
    const h = await stageRun(
      owned('person', { code: 'TOOL_MISSING', stage: 'install', message: '`pnpm` is not installed or not on PATH' }),
      { 'iii-cloud::handoff': { id: 'ho-d', marker: '[m]', reused: true, sent: true, session_id: 'sess-1' } },
      { openScreen: vi.fn() },
    )
    expect(title() ?? '').not.toContain('problem before')
    expect(stop()?.textContent).toContain('This one is yours to fix here; your agent can explain it.')
    expect(buttonsOf()).toEqual(['Run again', 'Ask the agent'])
    // The hand-off carries the failed run, as "Fix with your agent" does.
    await click([...(stop()?.querySelectorAll('button') ?? [])][1])
    await flush()
    expect(handoffs(h)[0].payload).toMatchObject({ problem_ids: ['local_run'] })
    // It says nothing of what a fix may do, so it lets it do nothing without asking.
    expect(stop()?.textContent).not.toContain('Your agent edits a copy')
    expect(handoffs(h)[0].payload).not.toHaveProperty('pressed')
    expect(text()).not.toContain("Sent to your agent's chat")
  })

  it('interrupted: a crash of the worker offers Run again, and the agent beside it', async () => {
    await stageRun(owned('interrupted', { code: 'RUN_PANIC', message: 'The run stopped unexpectedly.' }))
    expect(title() ?? '').not.toContain('problem before')
    expect(stop()?.textContent).toContain('interrupted')
    expect(buttonsOf()).toEqual(['Run again', 'Ask the agent'])
  })

  it("withheld: the person's open thing comes first, no fix offered and no count", async () => {
    const need = {
      ...rcVariables[0],
      id: 'p-cred',
      code: 'LITERAL_CREDENTIAL',
      file: null,
      line: null,
      source: 'cloud_plan' as const,
      severity: 'block' as const,
      owner: 'person' as const,
      title: 'A literal credential is in the compose file',
      detail: null,
    }
    await stageRun(owned('agent', {}, true, [need]))
    expect(stop()?.textContent).toContain('Your part comes first: A literal credential is in the compose file.')
    expect(buttonsOf()).toEqual(['Run again', 'Ask the agent'])
    expect(problemsText()).not.toContain('The local run stopped at Release')
  })

  it('a real question open: no "Fix with your agent", answer it first; a worker "asks" answer says the same', async () => {
    const asking = { ...note, question: 'Which database should the migration use?', question_source: 'agent' as const }
    const openScreen = vi.fn()
    await stageRun(release(asking), {}, { openScreen })
    expect(buttonsOf()).toEqual(['Open chat', 'Run again'])
    expect(stop()?.textContent).toContain("Answer your agent's question in the chat first, then press this again.")
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    expect(openScreen).toHaveBeenCalled()
    // the status shows no question, but the worker says one is open
    const reply = {
      'iii-cloud::handoff': { id: 'ho-d', marker: '[m]', reused: true, sent: false, asks: true, session_id: 'sess-1' },
    }
    const quietNote = { ...note, check: undefined }
    await stageRun({ ...release(quietNote), check: { ...release(note).check!, id: 'chk-asks' } }, reply, {
      openScreen: vi.fn(),
    })
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(stop()?.textContent).toContain("Answer your agent's question in the chat first, then press this again.")
    expect(stop()?.textContent).not.toContain("Sent to your agent's chat.")
  })

  it('the button waits six seconds from when the page saw the run end, only for an agent the worker continues', async () => {
    const first = () => [...(stop()?.querySelectorAll('button') ?? [])][0] as HTMLButtonElement
    const envOf = (st: Status) => st.check!.environment_id
    const callEnded = async (h: { host: never }, env: string) =>
      act(async () => {
        hubOf(h.host).checking(1, env)
        hubOf(h.host).checking(-1, env)
      })
    // a waiting agent on this environment, a check of the page just ended
    const w = release(note)
    const h = await stageRun(w, {}, { openScreen: vi.fn() })
    await callEnded(h as never, envOf(w))
    expect(first().disabled).toBe(true)
    expect(stop()?.textContent).toContain('Checking whether your agent took it…')
    // a stopped hand-off, a stalled one, and a retired done one are never continued: no wait
    for (const agent of [
      { ...note, state: 'stopped' as const },
      { ...note, state: 'stalled' as const, question_source: undefined },
      { ...note, state: 'done' as const, question_source: undefined },
    ]) {
      const base = release(agent as never)
      // a done hand-off is continued only while it is still the environment's current one
      const st = (
        agent.state === 'done' ? { ...base, handoff_brief: { ...base.handoff_brief!, handoff_id: 'retired' } } : base
      ) as Status
      const h2 = await stageRun(st, {}, { openScreen: vi.fn() })
      await callEnded(h2 as never, envOf(st))
      expect(first().disabled, agent.state).toBe(false)
    }
    // no hand-off at all (the first check from Setup): nobody can take it, so no wait
    const none = { ...w, agent: null, handoff_brief: null } as Status
    const h3 = await stageRun(none)
    await callEnded(h3 as never, envOf(none))
    expect(first().disabled).toBe(false)
    // a check that ended on another environment is not this one's wait
    const h4 = await stageRun(release(note), {}, { openScreen: vi.fn() })
    await callEnded(h4 as never, 'another-environment')
    expect(first().disabled).toBe(false)
  })

  it("a run the page saw end counts too, from the page's own clock", async () => {
    const w = release(note)
    const running = {
      ...w,
      check: { ...w.check!, run: { ...w.check!.run!, status: 'running' as const, error: null, finished_at: null } },
    } as Status
    const h = await stageRun(running, {}, { openScreen: vi.fn() })
    await fire(h, {
      kind: 'run',
      id: w.check!.run!.id,
      terminal: true,
      summary: '',
      record: { ...w.check!.run!, finished_at: '2001-01-01T00:00:00.000Z' },
    } as ChangeEvent)
    await flush()
    const first = [...(stop()?.querySelectorAll('button') ?? [])][0] as HTMLButtonElement
    expect(first?.disabled).toBe(true)
    expect(stop()?.textContent).toContain('Checking whether your agent took it…')
  })

  it("with a hand-off open the call carries no text (the worker's continue is the one message); without one it does", async () => {
    const reused = {
      'iii-cloud::handoff': { id: 'ho-d', marker: '[m]', reused: true, sent: true, session_id: 'sess-1' },
    }
    const h = await stageRun(release(note), reused, { openScreen: vi.fn() })
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(handoffs(h)).toHaveLength(1)
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).not.toHaveProperty('text')
    const h2 = await stageRun({ ...release(note), agent: null, handoff_brief: null }, marker)
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(h2.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toHaveProperty('text')
  })

  it('one voice: no "Tell it in the chat, or check again" beside the stop\'s Fix button, and a failed copy says so', async () => {
    const w = release({ ...note, state: 'waiting' as const, waiting_for: 'the check to end' } as never)
    const r = w.check!
    await stageRun({ ...w, check: { ...r, run: { ...r.run!, log_path: '/home/you/.iii-cloud/runs/x.log' } } })
    expect(region('Your agent')?.textContent).not.toContain('Tell it in the chat, or check again')
    expect(buttonsOf()).toContain('Fix with your agent')
    copyFlash.state = 'failed'
    await stageRun({ ...w, check: { ...r, run: { ...r.run!, log_path: '/home/you/.iii-cloud/runs/x.log' } } })
    expect(pipe()?.textContent).toContain('Could not copy: select the text.')
    copyFlash.state = 'idle'
  })

  it('"sent" follows what went into the chat: the page\'s own text counts, "Tell it" only when nothing did', async () => {
    const press = async (reply: object) => {
      await stageRun(
        release(note),
        { 'iii-cloud::handoff': { id: 'ho-d', marker: '[m]', reused: true, session_id: 'sess-1', ...reply } },
        { openScreen: vi.fn() },
      )
      await click([...(stop()?.querySelectorAll('button') ?? [])][0])
      await flush()
    }
    // the worker could not send the open problems (already told) but delivered the page's text: something went in
    await press({ sent: false, delivered: true })
    expect(stop()?.textContent).not.toContain('Tell it in the chat.')
    // nothing went in
    await press({ sent: false, delivered: false })
    expect(stop()?.textContent).toContain('Tell it in the chat.')
  })

  it('a plan that could not be read is said once, with one button when the run also failed; routes may be a value too', async () => {
    const w = release(note)
    const both = {
      ...w,
      agent: null,
      handoff_brief: null,
      check: {
        ...w.check!,
        plan: {
          ...w.check!.plan,
          status: 'unavailable' as const,
          error: { code: 'CLOUD_ERROR', message: 'iii cloud answered 503', status: 503 },
        },
      },
    } as Status
    await stageRun(both)
    await openStage("iii cloud's plan")
    const t = text()
    expect(t.split('Try again in a moment.').length - 1).toBe(1)
    expect(t).not.toContain("iii cloud couldn't check this commit just now")
    const buttons = [...el.querySelectorAll('.iii-cloud-cs-lfoot button')]
      .map((b) => b.textContent)
      .filter((x) => /Check again|Run again/.test(x ?? ''))
    expect(buttons).toEqual(['Check again'])
  })

  it('routes is a command stage too: a prefix read from a variable may be the cause', async () => {
    const atRoutes = owned('agent', {
      stage: 'routes',
      code: 'ROUTE_OUTSIDE_PREFIX',
      message: 'A route is outside its prefix.',
    })
    const answers = {
      'iii-cloud::values': () => ({
        ...rcValues,
        environment_id: atRoutes.project?.environment?.id,
        items: [valueItem('BASE_PATH', { suggestions: [] })],
      }),
    }
    await stageRun(atRoutes, answers)
    expect(region('Secrets & variables')?.textContent ?? '').toContain('If that command reads one of the names above')
    expect(region('Secrets & variables')?.textContent ?? '').not.toContain('values are not the cause')
  })

  it("a new hand-off answered with asks (the previous chat has a real question): the sentence, the chat, and none of the page's text", async () => {
    const reply = {
      'iii-cloud::handoff': { id: 'ho-new', marker: '[m]', asks: true, delivered: false, session_id: 'sess-old' },
    }
    const openScreen = vi.fn()
    const compose = await stageRun({ ...release(note), agent: null, handoff_brief: null }, reply, { openScreen })
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(stop()?.textContent).toContain("Answer your agent's question in the chat first, then press this again.")
    expect(openScreen).toHaveBeenCalled()
    // the compose fallback is not used: nothing goes into a chat
    expect(compose.compose).not.toHaveBeenCalled()
  })

  it("withheld names the person's blocking value, a database variable included: it is the person's once iii cloud has it", async () => {
    const hidden = {
      ...rcVariables[0],
      id: 'p-db-person',
      code: 'LOCAL_VARIABLE_UNSET',
      file: null,
      line: null,
      source: 'cloud_plan' as const,
      severity: 'block' as const,
      owner: 'person' as const,
      title: 'DATABASE_URL has no value here',
      detail: null,
    }
    await stageRun(owned('agent', {}, true, [hidden]))
    expect(stop()?.textContent).toContain('Your part comes first: 1 name has no value for the run on this machine.')
  })

  it("a route outside the http group is the person's: the worker's message, and the compose file to open (or the chat)", async () => {
    const route = {
      stage: 'routes' as const,
      code: 'ROUTE_OUTSIDE_HTTP_GROUP',
      message: 'A route is outside the http group.',
    }
    await stageRun(owned('person', route))
    expect(stop()?.textContent).toContain('A route is outside the http group.')
    const link = [...(stop()?.querySelectorAll('a') ?? [])].find((a) => linkText(a) === 'Open the compose file')
    expect(link?.getAttribute('href')).toContain('/blob/')
    const st = owned('person', route)
    await stageRun({ ...st, project: { ...st.project!, repository: '' } } as Status)
    expect(stop()?.textContent).toContain('Tell your agent in the chat.')
    expect([...(stop()?.querySelectorAll('a') ?? [])].some((a) => linkText(a) === 'Open the compose file')).toBe(false)
  })

  it('the "waiting" note is tied to its check like the others', async () => {
    const st = release(note)
    setLaunch({ kind: 'waiting', check: 'chk-another' })
    await stageRun(st)
    expect(text()).not.toContain('Waiting for it to pick this up')
    // The agent window says it; no bare line above the page.
    setLaunch({ kind: 'waiting', check: st.check!.id })
    await stageRun(st)
    expect(text()).not.toContain('Waiting for it to pick this up')
    setLaunch(null)
  })

  it('asks without a session (the older answer): the launch path runs, so the hand-off is not left without a chat', async () => {
    const reply = {
      'iii-cloud::handoff': { id: 'ho-new', marker: '[m]', asks: true, delivered: false, session_id: null },
    }
    const h = await stageRun({ ...release(note), agent: null, handoff_brief: null }, reply, { openScreen: vi.fn() })
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(h.compose).toHaveBeenCalled()
    expect(stop()?.textContent).not.toContain("Answer your agent's question in the chat first, then press this again.")
  })

  it("a hand-off quiet for 31 minutes is not current: no wait for the worker's continue", async () => {
    const first = () => [...(stop()?.querySelectorAll('button') ?? [])][0] as HTMLButtonElement
    const old = { ...note, last_activity_at: new Date(Date.now() - 31 * 60_000).toISOString() }
    const st = release(old as never)
    const h = await stageRun(st, {}, { openScreen: vi.fn() })
    await act(async () => {
      hubOf(h.host).checking(1, st.check!.environment_id)
      hubOf(h.host).checking(-1, st.check!.environment_id)
    })
    expect(first().disabled).toBe(false)
    expect(stop()?.textContent).not.toContain('Checking whether your agent took it…')
  })

  it('the "sent" sentence belongs to the check it was pressed for: a newer failure shows nothing stale', async () => {
    const reused = {
      'iii-cloud::handoff': { id: 'ho-d', marker: '[m]', reused: true, sent: true, session_id: 'sess-1' },
    }
    await stageRun(release(note), reused, { openScreen: vi.fn() })
    await click([...(stop()?.querySelectorAll('button') ?? [])][0])
    await flush()
    expect(text()).not.toContain("Sent to your agent's chat")
    // an hour later another check fails at Release: nothing was sent for it
    const next = release(note)
    await stageRun({ ...next, check: { ...next.check!, id: 'chk-newer' } })
    expect(pipe()?.textContent).toContain('Stopped at Release command')
    expect(stop()?.textContent).not.toContain("Sent to your agent's chat.")
    // ...nor in the page header
    expect(text()).not.toContain("Sent to your agent's chat")
  })

  it('an agent already on it: "Your agent is on it." and no button for it', async () => {
    await stageRun(release({ ...rcFixing.agent!, state: 'working' as const }))
    expect(stop()?.textContent).toContain('Your agent is on it.')
    expect([...(stop()?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toEqual(['Run again'])
  })

  it('an agent that is done: the stop offers no agent button (not "Fix with your agent", not "Open the check": this is the Check)', async () => {
    await stageRun(release({ ...rcFixing.agent!, state: 'done' as const }))
    const labels = [...(stop()?.querySelectorAll('button') ?? [])].map((b) => b.textContent)
    expect(labels).not.toContain('Open the check')
    expect(labels).not.toContain('Fix with your agent')
  })

  it("the run's whole log is one quiet line with a copy button under its last lines", async () => {
    const LOG = '/home/you/.iii-cloud/runs/run-1.log'
    const r = rcFixing.check!
    const w = {
      ...rcFixing,
      agent: null,
      handoff_brief: null,
      check: { ...r, problems: [], run: { ...r.run!, log_path: LOG } },
    } as Status
    await stageRun(w)
    const lines = pipe()
    expect(lines?.textContent).toContain(`The whole log: ${LOG}`)
    expect([...(lines?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toContain('Copy')
    await stageRun({ ...w, check: { ...w.check!, run: { ...w.check!.run!, log_path: null } } })
    expect(text()).not.toContain('The whole log')
  })
})

describe('the check, v7: the check under the agent, one list, a confirmation', () => {
  const noAgent = (st: Status) => ({ ...st, agent: null, handoff_brief: null })
  /** iii cloud's plan accepts the commit and Docker is off: the local run never started. */
  const dockerOff = (): Status => {
    const st = noAgent(B('deploy-passed'))
    return {
      ...st,
      check: {
        ...passed,
        ready: false,
        run: {
          ...passed.run!,
          status: 'failed',
          error: { stage: 'compose_up', code: 'DOCKER_MISSING', message: 'Docker is not running', owner: 'person' },
        },
      },
    } as Status
  }
  it('the agent has one window over the page; its question is in it, and its two actions together', async () => {
    const asking = { ...agent('waiting_for_you'), question: 'Keep Node and pnpm?', question_source: 'agent' as const }
    await stage({ ...B('deploy-problems'), agent: asking }, {}, { openScreen: vi.fn() })
    const bar = region('Your agent')
    // Its window floats over the page, whole under it; the question is in it, and its two actions together.
    expect(el.querySelector('.iii-cloud-cs')?.contains(bar as Element)).toBe(false)
    expect(bar?.closest('.iii-cloud-mini-slot')?.parentElement?.lastElementChild).toBe(
      bar?.closest('.iii-cloud-mini-slot'),
    )
    expect(bar?.textContent).toContain('Asks you')
    expect(bar?.querySelector('.iii-cloud-mini-ask')?.textContent).toContain('Keep Node and pnpm?')
    expect(
      [...(bar?.querySelectorAll('.iii-cloud-mini-field button, .iii-cloud-mini-foot button') ?? [])].map(
        (b) => b.textContent,
      ),
    ).toEqual(['Stop', '', 'Open full chat'])
    // Not started: there is no bar. Fixing starts in the detail of a row, a secondary button (one primary per view).
    await stage(B('deploy-problems'))
    expect(region('Your agent')).toBeNull()
    expect(btn('Fix with your agent')?.getAttribute('data-variant')).toBe('secondary')
    expect(btn('Fix all with your agent')).toBeNull()
  })

  it('a value of the person that the page hides (a database name) still holds the run: it waits for a value', async () => {
    const s = B('deploy-problems')
    const unset = {
      ...problems[0],
      id: 'p-unset',
      code: 'LOCAL_VARIABLE_UNSET',
      source: 'check_here' as const,
      owner: 'person' as const,
      severity: 'block' as const,
      title: 'POSTGRES_PASSWORD has no value here',
      variable: 'POSTGRES_PASSWORD',
    }
    await stage({ ...s, agent: null, check: { ...s.check!, problems: [unset], run: null } } as unknown as Status)
    expect(lineOf('Local run').textContent).toContain(
      'The local run waits for POSTGRES_PASSWORD, which has no value on this machine',
    )
    expect(lineOf('Local run').textContent).not.toContain('Runs after the plan')
  })

  describe('MOT-6326: the check says which value holds the local run, and the way on', () => {
    const unset = (name: string, over: object = {}) => ({
      ...problems[0],
      id: `p-${name}`,
      code: 'LOCAL_VARIABLE_UNSET',
      source: 'check_here' as const,
      owner: 'person' as const,
      severity: 'block' as const,
      title: `${name} has no value here`,
      detail: null,
      ...over,
    })
    const waiting = (...ps: object[]) =>
      ({
        ...B('deploy-passed'),
        check: { ...passed, ready: false, deployable: true, run: null, problems: ps },
      }) as unknown as Status

    it('one value: its name in the title, the line and the step; Deploy stays open', async () => {
      await stage(waiting(unset('GH_TOKEN')))
      expect(title()).toBe("iii cloud's plan accepts 9c04e7f · the local run waits for GH_TOKEN")
      expect(text()).toContain(
        'Not everything was checked here: the local run waits for GH_TOKEN, which has no value on this machine. You can still deploy.',
      )
      expect(stageCard('Local run')?.querySelector('.iii-cloud-pipe-time')?.textContent).toBe('waits for GH_TOKEN')
      expect(deployButton()?.hasAttribute('disabled')).toBe(false)
      // The step opens on why, and its button goes to the values card.
      await openStage('Local run')
      const seen = vi.fn()
      const card = region('Secrets & variables') as HTMLElement
      card.scrollIntoView = seen
      await click(btn('See the values'))
      expect(seen).toHaveBeenCalled()
      expect(card.contains(document.activeElement)).toBe(true)
      expect((await confirmation())?.textContent).toContain(
        'Not checked here: the local run waits for GH_TOKEN, which has no value on this machine.',
      )
    })

    it('a second press while the skip is on its way sends nothing', async () => {
      let done = (_: unknown) => {}
      const items = [valueItem('GH_TOKEN', { need: 'required', default: null, in_cloud: 'set', here: 'unset' })]
      const h = await stage(waiting(unset('GH_TOKEN')), {
        'iii-cloud::values': { ...rcValues, environment_id: passed.environment_id, items },
        'iii-cloud::values::skip': () => new Promise((r) => (done = r)),
      })
      await click(btn('Run without GH_TOKEN'))
      expect(btn('Run without GH_TOKEN')?.hasAttribute('disabled')).toBe(true)
      await click(btn('Run without GH_TOKEN'))
      // The values card's own button waits for the same skip.
      expect(btn('Run without them here')?.hasAttribute('disabled')).toBe(true)
      await click(btn('Run without them here'))
      expect(h.calls.filter((c) => c.id === 'iii-cloud::values::skip')).toHaveLength(1)
      await act(async () => done({ names: ['GH_TOKEN'] }))
      await flush()
      expect(h.calls.filter((c) => c.id === 'iii-cloud::check')).toHaveLength(1)
    })

    it('one press beside the words runs without it: the name is skipped, then it checks', async () => {
      const h = await stage(waiting(unset('GH_TOKEN')), { 'iii-cloud::values::skip': { names: ['GH_TOKEN'] } })
      await click(btn('Run without GH_TOKEN'))
      await flush()
      const sent = h.calls.filter((c) => /::(values::skip|check)$/.test(c.id))
      expect(sent).toMatchObject([
        { id: 'iii-cloud::values::skip', payload: { names: ['GH_TOKEN'], skip: true } },
        { id: 'iii-cloud::check', payload: { run: true, from_page: true } },
      ])
    })

    it('more than one: how many, and all of them skipped at once', async () => {
      const h = await stage(waiting(unset('GH_TOKEN'), unset('STRIPE_KEY')), { 'iii-cloud::values::skip': {} })
      expect(title()).toBe("iii cloud's plan accepts 9c04e7f · the local run waits for 2 values")
      await click(btn('Run without them'))
      expect(h.calls.find((c) => c.id === 'iii-cloud::values::skip')).toMatchObject({
        payload: { names: ['GH_TOKEN', 'STRIPE_KEY'] },
      })
    })

    it('a value the person skipped holds nothing: the run did not start, and one press runs it', async () => {
      const h = await stage(waiting(unset('GH_TOKEN', { skipped: true })))
      expect(title()).toBe("iii cloud's plan accepts 9c04e7f · the local run hasn't started")
      await click(btn('Run it here'))
      expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::check', payload: { run: true, from_page: true } })
    })
  })

  describe('MOT-6328: a check whose commit is live says so', () => {
    const dev = B('deploy-passed').project!.environment!.id
    const list = (over: object = {}) =>
      cloudAnswers({
        [apiPath('/deployments', dev)]: {
          deployments: [
            {
              id: live6.id,
              number: live6.number,
              environment_id: dev,
              type: 'push',
              status: 'ready',
              current: true,
              commit: { sha: passed.commit },
              triggered_by: { user_id: null, api_key_id: null },
              created_at: live6.created_at,
              finished_at: null,
              ...over,
            },
          ],
        },
      })
    const steps = () => [...el.querySelectorAll('ol.iii-cloud-pipe .iii-cloud-pipe-time')].map((b) => b.textContent)
    const at = (over: object = {}, deploys = [{ ...live6, commit: { ...live6.commit, sha: passed.commit } }]) =>
      ({ ...B('deploy-passed'), deploys, check: { ...passed, ...over } }) as unknown as Status

    it('the title, the pill, the last step and what it checked; its deployment is the main action', async () => {
      const h = await stage(at(), list())
      expect(title()).toBe(`9c04e7f is live in dev · deployment #${live6.number}`)
      expect(el.querySelector('.cl-pagehead .cl-pill')?.textContent).toBe('Live')
      expect(steps().at(-1)).toBe(`live · #${live6.number}`)
      expect(region('What it checked')?.textContent).not.toMatch(/commits? dev doesn't have/)
      expect(text()).not.toContain('waits for you')
      expect(btn('Do it for me')).toBeNull()
      await click(btn(`See deployment #${live6.number}`))
      expect(h.go).toHaveBeenCalledWith({ at: 'env', env: dev, deploy: live6.id })
      // The same commit can go again (a value may have changed), as a second action with its confirmation.
      await click(btn('Deploy again'))
      await flush()
      expect(el.querySelector('[role=dialog]')?.textContent).toContain('this deploys the same commit again.')
    })

    it('live without a local run: not "not everything was checked, you can still deploy"', async () => {
      await stage(at({ ready: false, deployable: true, run: null }), list())
      expect(title()).toContain('is live in dev')
      expect(text()).not.toContain('You can still deploy')
    })

    it('live with a failed local run: still live, and the failure keeps its line', async () => {
      const failed = B('deploy-problems').check!.run!
      expect(failed.status).toBe('failed')
      await stage(at({ ready: false, deployable: true, run: { ...failed, commit: passed.commit } }), list())
      expect(title()).toContain('is live in dev')
      expect(
        foundRows()
          .map((r) => r.textContent)
          .join(),
      ).toContain('The local run stopped at')
    })

    it('live with only a finding about the local run: still live', async () => {
      const engine = {
        ...problems[0],
        id: 'p-engine',
        code: 'LOCAL_ENGINE_VERSION',
        source: 'check_here' as const,
        owner: 'agent' as const,
        severity: 'block' as const,
        title: 'The engine here is another version',
      }
      await stage(at({ ready: false, deployable: true, run: null, problems: [engine] }), list())
      expect(title()).toContain('is live in dev')
      expect(
        foundRows()
          .map((r) => r.textContent)
          .join(),
      ).toContain('The engine here is another version')
    })

    it('the same commit sent again and not served: something of it did not go live', async () => {
      const read = list()['iii-cloud::api'] as (p: unknown) => { body: { deployments: object[] } }
      const after = (over: object) => ({
        'iii-cloud::api': (p: unknown) => {
          const out = read(p)
          const now = out.body?.deployments?.[0]
          if (!now) return out
          const next = { ...now, id: 'dep-next', number: live6.number + 1, current: false, ...over }
          return { ...out, body: { ...out.body, deployments: [next, now] } }
        },
      })
      await stage(at(), after({ status: 'failed' }))
      expect(title()).not.toContain('is live')
      // Another commit's failure says nothing of this one.
      await stage(at(), after({ status: 'failed', commit: { sha: 'f'.repeat(40) } }))
      expect(title()).toContain('is live in dev')
    })

    it('a list whose last read failed is old: it says nothing is live', async () => {
      let down = false
      const read = list()['iii-cloud::api'] as (p: unknown) => unknown
      const ahead = { commits: [{ sha: passed.commit, message: 'one' }] }
      const h = await stageLive(at(ahead), {
        'iii-cloud::api': (p: unknown) =>
          down ? { status: 503, body: { code: 'CLOUD_ERROR', message: 'down' } } : read(p),
      })
      expect(title()).toContain('is live in dev')
      await click(btn('Deploy again'))
      await flush()
      const dialog = () => el.querySelector('[role=dialog]')?.textContent
      expect(dialog()).toMatch(/nothing dev doesn't have/i)
      down = true
      await h.show({ ...at(ahead), refreshed_at: new Date().toISOString() } as Status)
      expect(title()).not.toContain('is live')
      // Nor does the confirmation go by it: the check's own count of commits is back.
      expect(dialog()).toContain("1 commit dev doesn't have")
    })

    it("a deployment this machine has no record of opens the environment's list", async () => {
      const h = await stage(at({}, []), list())
      await click(btn(`See deployment #${live6.number}`))
      expect(h.go).toHaveBeenCalledWith({ at: 'deployments', env: dev })
    })

    const noFile = (s: Status) =>
      ({ ...s, project: { ...s.project!, environment: { ...s.project!.environment!, manifest: null } } }) as Status

    it('not live: another commit serves, the list was not read, or it was checked with another compose file', async () => {
      for (const [s, answers] of [
        [at(), list({ commit: { sha: 'f'.repeat(40) } })],
        [at(), cloudAnswers({})],
        [at({ manifest: 'other/worker-compose.yaml' }), list()],
        // An environment that names no file follows the root one, not any.
        [noFile(at({ manifest: 'other/worker-compose.yaml' })), list()],
      ] as const) {
        await stage(s, answers)
        expect(title()).not.toContain('is live')
        expect(btn('Deploy again')).toBeNull()
      }
    })
  })

  it('the check is two stages and a deploy, each a card that shows its stage; the row in evidence lights its stage', async () => {
    await stage(B('deploy-problems'))
    const plan = lineOf("iii cloud's plan")
    const run = lineOf('Local run')
    // Each card says what it found and when.
    expect(plan.textContent).toMatch(/1 problem blocks the deploy/)
    expect(plan.textContent).toMatch(/done · /)
    expect(run.textContent).toContain('Stopped at Release command')
    // The default: the plan's blocking problem; its stage card is lit, but no stage is pressed.
    expect(foundRows()[0].getAttribute('aria-current')).toBe('true')
    expect(plan.hasAttribute('data-linked')).toBe(true)
    expect(plan.getAttribute('aria-pressed')).toBe('false')
    await click(run)
    expect(run.getAttribute('aria-pressed')).toBe('true')
    expect(foundRows().some((r) => r.getAttribute('aria-current') === 'true')).toBe(false)
    expect(pane()?.textContent).toContain('Install exactly what the lock file says')
    expect(pane()?.textContent).toContain('permission denied to create extension')
    await click(plan)
    expect(plan.getAttribute('aria-pressed')).toBe('true')
    expect(run.getAttribute('aria-pressed')).toBe('false')
    expect(pane()?.querySelector('.iii-cloud-cs-rows')).toBeTruthy()
    expect(pane()?.textContent).not.toContain('permission denied to create extension')
  })

  it('Docker off does not hold Deploy: it is open, a line under the title and the confirmation say what was not checked', async () => {
    const h = await stage(dockerOff(), { 'iii-cloud::deploy': { id: 'dep-9', number: 9 } })
    expect(title()).toBe("iii cloud's plan accepts 9c04e7f · the local run didn't finish")
    expect(text()).toContain(
      "Not everything was checked here: Docker isn't installed on this machine, so the local run didn't finish. You can still deploy.",
    )
    expect(deployButton()?.hasAttribute('disabled')).toBe(false)
    // The check's own trouble is in its stage, with the way on.
    expect(lineOf('Local run').textContent).toContain("Docker isn't installed on this machine")
    await openStage('Local run')
    expect([...el.querySelectorAll('a')].some((a) => linkText(a) === 'How to install Docker')).toBe(true)
    // The confirmation: first row says what was not checked here; the name is typed because nothing ran here.
    const dialog = await confirmation()
    const first = dialog?.querySelector('.iii-cloud-cs-does li')
    expect(first?.textContent).toContain(
      "Not checked here: the local run didn't finish (Docker isn't installed on this machine)",
    )
    expect(first?.textContent).toContain('iii cloud runs its own checks')
    expect(first?.textContent).toMatch(/keeps serving|what is live keeps serving/)
    expect(dialog?.querySelector('input')).toBeTruthy()
    const go = [...(dialog?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Deploy')
    expect(go?.hasAttribute('disabled')).toBe(true)
    await type(dialog?.querySelector('input') ?? null, 'dev')
    expect(go?.hasAttribute('disabled')).toBe(false)
    await click(go)
    expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({ check_id: passed.id })
  })

  const production = (over: Partial<Status> = {}): Status => ({ ...base, check: ready, checks: [], pr: null, ...over })

  it('the pull request the worker just opened takes the place of "No pull request yet" with nothing read again (D-174)', async () => {
    const h = await stage(production(), marker)
    expect(text()).toContain('No pull request yet.')
    const before = h.calls.length
    const record = { ...pr, number: 77, head_sha: ready.commit }
    await act(async () => void h.handlers.get(`${EVENTS_FN}::console-test`)?.({ kind: 'pull', id: '77', record }))
    expect(text()).not.toContain('No pull request yet.')
    expect(text()).toContain('#77')
    expect(h.calls).toHaveLength(before)
  })

  it('production with no pull request: the main button asks your agent to open it, then it merges and deploys', async () => {
    const h = await stage(production(), marker)
    expect(title()).toMatch(/production deploys through a pull request|problems? before production/)
    expect(text()).toContain('No pull request yet.')
    const main = [...el.querySelectorAll('button[data-variant=primary]')].map((b) => b.textContent)
    expect(main).toContain('Ask your agent to open the pull request')
    expect(btn('Merge and deploy to production…')).toBeNull()
    await click(btn('Ask your agent to open the pull request'))
    await flush()
    expect(handoffs(h)[0]).toMatchObject({ payload: { kind: 'pull_request' } })
    // With the pull request open it is the main button, and its link is in the line under the title.
    await stage(production({ pr }), { 'iii-cloud::deploy': { id: 'dep-1', number: 1 } })
    expect(btn('Merge and deploy to production…')?.getAttribute('data-variant')).toBe('primary')
    expect(text()).toContain(`Pull request #${pr.number}`)
    expect(
      [...el.querySelectorAll('.cl-pagehead .iii-cloud-cs-sub a')].some((a) => linkText(a) === 'Open on GitHub'),
    ).toBe(true)
    expect(btn('Ask your agent to open the pull request')).toBeNull()
  })

  it("a deploy-fix agent locks only a check of the failed deployment's own commit; its fix's check is like any other", async () => {
    const fixing = { ...agent('waiting_for_you'), kind: 'deploy_fix' as const }
    // The agent's fix: a check of another commit, plan clean, while the agent waits for the person.
    await stage(production({ agent: fixing, deploys: [failedDeploy] }))
    // The agent is on it: the head offers its chat, never a second message.
    expect(btn('Send to your agent')).toBeNull()
    expect(btn('Ask your agent to open the pull request')).toBeNull()
    expect(btn('Open chat')).toBeTruthy()
    // A check of the failed deployment's own commit is not a go-ahead.
    await stage(
      production({ agent: fixing, deploys: [failedDeploy], check: { ...ready, commit: failedDeploy.commit.sha } }),
    )
    expect(btn('Ask your agent to open the pull request')).toBeNull()
    expect(deployButton()?.hasAttribute('disabled')).toBe(true)
    // Production with its pull request: "Merge and deploy" is open on the fix's check.
    await stage(production({ agent: fixing, deploys: [failedDeploy], pr }))
    expect(btn('Merge and deploy to production…')?.hasAttribute('disabled')).toBe(false)
    // Dev: "Deploy to dev" is open on the fix's clean check while the agent waits; the failed commit's check is not.
    const dev = B('deploy-passed')
    const failedDev = { ...failedDeploy, environment_id: dev.check!.environment_id }
    await stage({ ...dev, agent: fixing, deploys: [failedDev] })
    expect(btn('Deploy to dev')?.hasAttribute('disabled')).toBe(false)
    await stage({
      ...dev,
      agent: fixing,
      deploys: [{ ...failedDev, commit: { sha: dev.check!.commit, message: null } }],
    })
    expect(deployButton()?.hasAttribute('disabled')).toBe(true)
  })

  it("on its fix's check, a deploy-fix agent keeps its own bar, and the failed deployment is not a problem there", async () => {
    const working = { ...agent('working'), kind: 'deploy_fix' as const }
    await stage(production({ agent: working, deploys: [failedDeploy] }))
    expect(title()).not.toContain('open here')
    expect(problemsText()).not.toContain(failedDeploy.failure?.title ?? `#${failedDeploy.number}`)
    const bar = region('Your agent')
    expect(bar?.textContent).not.toContain('can fix')
    expect([...(bar?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toContain('Stop')
    // On the failed commit's own check, the failure is the agent's line.
    await stage(
      production({ agent: working, deploys: [failedDeploy], check: { ...ready, commit: failedDeploy.commit.sha } }),
    )
    expect(problemsText()).toContain(failedDeploy.failure?.title ?? `#${failedDeploy.number}`)
  })

  it('the failed deployment a deploy-fix agent is on is the one its hand-off names, not the newest failed one', async () => {
    const fixing = { ...agent('waiting_for_you'), kind: 'deploy_fix' as const }
    // A newer failure of the checked commit, and the hand-off's own (another commit).
    const newer = { ...failedDeploy, id: 'dep-new', number: 43, commit: { sha: ready.commit, message: null } }
    const brief = {
      handoff_id: 'h1',
      kind: 'deploy_fix',
      agent_problems: [],
      person_problems: [],
      deploy: { id: failedDeploy.id, stage: null, worker: null, code: null, hint: null, log_tail: [] },
    } as never
    await stage(production({ agent: fixing, deploys: [newer, failedDeploy], handoff_brief: brief }))
    expect(btn('Open chat')).toBeTruthy()
    // Without a brief naming it, the newest failed one stands in (an older worker), and its check is locked.
    await stage(production({ agent: fixing, deploys: [newer, failedDeploy], handoff_brief: null }))
    expect(btn('Ask your agent to open the pull request')).toBeNull()
  })

  describe('deployment #31, held by its plan (registry · production, 03/12)', () => {
    const held = { ...planHeld31, environment_id: base.project!.environment!.id }
    const pipeTimes = () => [...el.querySelectorAll('ol.iii-cloud-pipe .iii-cloud-pipe-time')].map((b) => b.textContent)

    it('B: it is not "waiting for your confirmation": its true words, no Watch, and Merge and deploy stays open', async () => {
      await stage(production({ pr, deploys: [held] }))
      const t = text()
      expect(t).toContain("Deployment #31 can't start: iii cloud's plan blocks 49a3c5c")
      expect(t).toContain(`Deploying ${ready.commit.slice(0, 7)} replaces it.`)
      expect(t).not.toContain('waits for your confirmation')
      expect(btn('Watch deployment #31')).toBeNull()
      expect(btn('Cancel deployment #31')).toBeTruthy()
      expect([...el.querySelectorAll('a')].map((a) => linkText(a))).toContain('Open it in iii cloud')
      expect(btn('Merge and deploy to production…')?.hasAttribute('disabled')).toBe(false)
      expect(pipeTimes().at(-1)).toBe('waits for you')
      expect(
        deployLockReason(production({ pr, deploys: [held] }), held.environment_id, { stale: false, sending: false }),
      ).toBeNull()
    })

    it('B: a held deployment with no plan error keeps waiting for the confirmation, and keeps the lock', async () => {
      const confirm = { ...held, error: null }
      await stage(production({ pr, deploys: [confirm] }))
      expect(text()).toContain('Deployment #31 waits for your confirmation')
      expect(btn('Merge and deploy to production…')?.hasAttribute('disabled')).toBe(true)
    })

    it('A: the deploy-fix agent at work shows its window on the passed check, with no "Send to your agent"', async () => {
      await stage(production({ pr: null, deploys: [held], agent: deployFixer }))
      expect(region('Your agent')?.className).toBe('iii-cloud-mini')
      expect(btn('Send to your agent')).toBeNull()
      expect(btn('Do it for me')).toBeNull()
    })

    it('E: asking for the pull request when it is open for the checked commit sends nothing', async () => {
      const h = await stage(production({ pr, deploys: [held], agent: deployFixer }), marker)
      const st = production({ pr: { ...pr, head_sha: ready.commit }, deploys: [held], agent: deployFixer })
      await act(async () => void (await handOff(h.host, st, 'pull_request')))
      expect(handoffs(h)).toHaveLength(0)
    })

    it('C: sending to the agent leaves no bare "Sent to your agent\'s chat" line above the page', async () => {
      setLaunch({ kind: 'sent', check: ready.id })
      await stage(production({ pr: null, deploys: [held], agent: deployFixer }))
      expect(text()).not.toContain("Sent to your agent's chat")
      setLaunch(null)
    })
  })

  it("what locks Deploy and is not the code is one notice above the agent's bar, with its action", async () => {
    const s = B('deploy-passed')
    const blocked = {
      ...pr,
      state: 'OPEN' as const,
      head_sha: s.check!.commit,
      checks: 'failing' as const,
      main_moved: false,
    }
    const prod = { ...s.project!, environment: { ...s.project!.environment!, production: true } }
    await stage({ ...s, project: prod, pr: blocked })
    const notice = [...el.querySelectorAll('[role=status]')].find((n) => n.textContent?.includes("can't be merged yet"))
    expect(notice).toBeTruthy()
    expect(notice?.textContent).toContain('GitHub checks failed')
    expect([...(notice?.querySelectorAll('a') ?? [])].map((a) => linkText(a))).toEqual(['Open on GitHub'])
    // Above the check, and Deploy is locked by it.
    expect(
      (notice as Element).compareDocumentPosition(region('What the check found') as Element) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy()
    expect(deployButton()?.hasAttribute('disabled')).toBe(true)
  })

  it('a branch another environment follows is a problem of the list, not a line of a card', async () => {
    const r = B('deploy-review')
    const p0 = r.project as NonNullable<Status['project']>
    const env = { ...p0.environment!, branch: p0.default_branch! }
    const own = wayOf(r, env)
    const mine = { ...p0, environment: env, environments: p0.environments.map((e) => (e.id === env.id ? env : e)) }
    const target = own.way === 'assisted' && own.own ? own.own : 'x'
    const other = { ...p0.environments[0], id: 'e-other', name: 'staging', branch: target }
    await stage({ ...r, project: { ...mine, environments: [...mine.environments, other] } })
    expect(youItems().map((i) => i.querySelector('.iii-cloud-cs-fname > span')?.textContent)).toEqual([
      `staging follows ${target}`,
    ])
  })

  it('production with no pull request: no control deploys, and what came after the check has its own way (R13)', async () => {
    const s = B('state-outdated')
    const prod = { ...s.project!, environment: { ...s.project!.environment!, production: true } }
    await stage({ ...s, project: prod, pr: null })
    const deploys = () =>
      [...el.querySelectorAll('button:not(.iii-cloud-pipe-step)')].filter((b) =>
        /^(Deploy\b|Merge and deploy)/.test(b.textContent ?? ''),
      )
    expect(deploys()).toEqual([])
    // A check of production is refused the folder's commits: nothing offers it.
    const facts = el.querySelector('.iii-cloud-cs-facts')
    expect(facts?.textContent).toContain('moved after the check')
    expect([...(facts?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toContain(
      'Publish with your agent',
    )
    expect(facts?.textContent).toContain(PRESS_PUBLISH('the newer commits'))
    expect(text()).not.toMatch(/Check [0-9a-f]{7}/)
  })

  it('"You can still deploy" only when Deploy is open; with no pull request the next step is said instead', async () => {
    const st = dockerOff()
    await stage(st)
    expect(text()).toContain('You can still deploy.')
    expect(text()).toContain('You can still deploy: the confirmation says what was not checked here.')
    const prod = { ...st.project!, environment: { ...st.project!.environment!, production: true } }
    await stage({ ...st, project: prod, pr: null })
    expect(text()).not.toContain('You can still deploy')
    expect(text()).toContain('Your agent opens the pull request next.')
    // Locked by a deployment going: nothing says it can deploy.
    const going = boards['deploy-follow-running'].status.deploys[0]
    await stage({
      ...st,
      deploys: [{ ...going, check_id: 'other', environment_id: st.project?.environment?.id ?? '' }],
    })
    expect(text()).not.toContain('You can still deploy')
  })

  it('the title is about what Deploy waits for: only the agent\'s failed run is not "N problems before dev"', async () => {
    const st = dockerOff()
    const failed = {
      ...st,
      check: {
        ...st.check!,
        run: { ...st.check!.run!, error: { stage: 'release', code: 'RELEASE_FAILED', message: 'x', owner: 'agent' } },
      },
    } as Status
    await stage(failed)
    expect(title()).toBe("iii cloud's plan accepts 9c04e7f · the local run didn't finish")
    expect(problemsText()).toContain('The local run stopped at')
    expect(deployButton()?.hasAttribute('disabled')).toBe(false)
  })

  it('a new check goes back to the default selection; a running check shows no old failure', async () => {
    const st = B('deploy-problems')
    const h = await stage(st)
    const run = () => lineOf('Local run')
    expect(foundRows()[0].getAttribute('aria-current')).toBe('true')
    await click(run())
    expect(run().getAttribute('aria-pressed')).toBe('true')
    await fire(h, {
      kind: 'check',
      id: 'chk-new',
      terminal: true,
      summary: '',
      record: { ...st.check!, id: 'chk-new', checked_at: new Date(Date.now() + 60_000).toISOString() },
    } as ChangeEvent)
    expect(run().getAttribute('aria-pressed')).toBe('false')
    expect(foundRows()[0].getAttribute('aria-current')).toBe('true')
    // While a check is in flight the old run's failure is not shown as a foot.
    const d = await stage(dockerOff())
    expect(el.querySelector('.iii-cloud-cs-lfoot[data-for=docker]')).toBeTruthy()
    await act(async () => hubOf(d.host).checking(1))
    expect(el.querySelector('.iii-cloud-cs-lfoot[data-for=docker]')).toBeNull()
  })

  it('a deployment held in iii cloud says it waits for confirmation and offers to open it there', async () => {
    const s = B('deploy-passed')
    const held = {
      ...serving5,
      id: 'dep-held',
      number: 11,
      environment_id: s.check!.environment_id,
      status: 'needs_action' as const,
      outcome: 'running' as const,
      finished_at: null,
      check_id: s.check!.id,
      approved_by_worker: true,
    }
    await stage({ ...s, deploys: [held, ...s.deploys] })
    const notice = [...el.querySelectorAll('[role=status]')].find((n) => n.textContent?.includes('#11'))
    expect(notice?.textContent).toContain('waits for your confirmation')
    expect(notice?.textContent).not.toContain('already running')
    expect([...(notice?.querySelectorAll('a') ?? [])].map((a) => linkText(a))).toEqual(['Open it in iii cloud'])
    expect(notice?.querySelector('a')?.getAttribute('href')).toContain('/deployments/11')
    // One started elsewhere: the same link.
    await stage({ ...s, deploys: [{ ...held, check_id: null, approved_by_worker: false }, ...s.deploys] })
    const other = [...el.querySelectorAll('[role=status]')].find((n) =>
      n.textContent?.includes('is waiting for confirmation in iii cloud'),
    )
    expect([...(other?.querySelectorAll('a') ?? [])].map((a) => linkText(a))).toEqual(['Open it in iii cloud'])
  })
})

describe('the review fixes', () => {
  const runFailed = (error: object): Status => {
    const st = { ...B('deploy-passed'), agent: null, handoff_brief: null } as Status
    return {
      ...st,
      check: {
        ...passed,
        ready: false,
        run: { ...passed.run!, status: 'failed', error: { stage: 'compose_up', owner: 'person', ...error } },
      },
    } as Status
  }
  const liveText = () => el.querySelector('[data-live-region]')?.textContent

  it("a failed run with Deploy locked: the stop's first way on is the header's primary, and Deploy says why it waits", async () => {
    const st = runFailed({
      code: 'RELEASE_FAILED',
      stage: 'release',
      message: 'pnpm db:migrate exited 1',
      owner: 'person',
    })
    await stage({
      ...st,
      check: { ...st.check!, deployable: false, plan: { ...st.check!.plan, status: 'blocked' } },
    } as Status)
    const head = el.querySelector('.cl-pagehead-actions > .iii-cloud-row')
    const primary = head?.querySelector('button[data-variant=primary]')
    expect(primary?.hasAttribute('disabled')).toBe(false)
    expect(primary?.textContent).toBe('Run again')
    expect(head?.textContent).not.toContain('Deploy to')
    expect(el.querySelector('.iii-cloud-cs-reason')?.textContent).toMatch(/^Deploy to \w+: unlocks when/)
  })

  it('the compose-file row says what differs, by its count', async () => {
    const opened = async (st: Status) => {
      await stage(st)
      await openStage("iii cloud's plan")
    }
    const st = B('state-override')
    await opened(st)
    expect(text()).toContain('A setting in iii cloud differs from your compose file')
    expect(text()).not.toContain("iii cloud's settings match your compose file")
    await opened(B('deploy-passed'))
    expect(text()).toContain("iii cloud's settings match your compose file")
  })

  it('Docker: each code has its own headline; its own words show for a failure', async () => {
    await stage(runFailed({ code: 'DOCKER_NOT_RUNNING', message: 'Cannot connect to the Docker daemon' }))
    expect(lineOf('Local run').textContent).toContain("Docker isn't running on this machine")
    await stage(runFailed({ code: 'DOCKER_PERMISSION', message: 'permission denied' }))
    expect(lineOf('Local run').textContent).toContain("This user isn't allowed to use Docker on this machine")
    await stage(runFailed({ code: 'DOCKER_FAILED', message: 'image pull limit reached' }))
    await openStage('Local run')
    expect(text()).toContain('image pull limit reached.')
  })
  it('a build or a worker that fails here should fail in iii cloud too: the fix comes first, and Deploy stays open', async () => {
    const headButtons = () => [...(el.querySelector('.cl-pagehead-actions')?.querySelectorAll('button') ?? [])]
    const primaries = () => headButtons().filter((b) => b.dataset.variant === 'primary')
    const broken = runFailed({ code: 'BUILD_FAILED', stage: 'build', message: '`tsc` exited 2.', owner: 'agent' })
    const h = await stage(broken)
    expect(title()).toBe("iii cloud's plan accepts 9c04e7f · the build failed here")
    expect(text()).toContain(
      'The build failed here. iii cloud runs the same build, so it should fail there too. You can still deploy.',
    )
    expect(text()).not.toContain('Nothing locks Deploy.')
    expect(primaries().map((b) => b.textContent)).toEqual(['Fix with your agent'])
    // What the press lets the agent do is said beside it.
    expect(el.querySelector('.cl-pagehead .iii-cloud-pressnote')).toBeTruthy()
    // No lock: Deploy is there to press, and its dialog says the same.
    expect(deployButton()?.hasAttribute('disabled')).toBe(false)
    const dialog = await confirmation()
    expect(dialog?.textContent).toContain(
      'The build failed here: iii cloud runs the same build, so it should fail there too; what is live keeps serving if it does.',
    )
    await click(btn('Cancel'))
    await click(primaries()[0])
    expect(handoffs(h)[0].payload).toMatchObject({ pressed: true, problem_ids: ['local_run'] })

    // The agent is on it: nothing to press first, and running it again is not what the page asks for.
    await stage({ ...broken, agent: { ...rcFixing.agent!, environment_id: broken.check!.environment_id } })
    expect(text()).toContain('should fail there too')
    expect(primaries()).toEqual([])
    expect(el.querySelector('.cl-pagehead .iii-cloud-pressnote')).toBeNull()

    await stage(runFailed({ code: 'WORKERS_NOT_READY', stage: 'workers', message: 'x', owner: 'agent' }))
    expect(text()).toContain("A worker didn't start here. iii cloud starts the same code, so it should fail there too.")
    expect(primaries().map((b) => b.textContent)).toEqual(['Fix with your agent'])

    // What may be this machine's says nothing of iii cloud, and Deploy is what the page asks for.
    await stage(runFailed({ code: 'RUN_TIMEOUT', stage: 'build', message: 'x', owner: 'agent' }))
    expect(text()).not.toContain('should fail there too')
    expect(primaries().map((b) => b.textContent)).toEqual([expect.stringMatching(/^Deploy to/)])
  })

  it('a running local run has a Stop that calls check::cancel; the cancelled run says so plainly', async () => {
    const running = B('deploy-checking')
    const h = await stage(running, { 'iii-cloud::check::cancel': { status: 'failed' } })
    await openStage('Local run')
    await click(btn('Stop the local run'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::check::cancel')?.payload).toEqual({
      run_id: running.check?.run?.id,
    })
    expect(running.check?.run?.id).toBeTruthy()
    await stage(runFailed({ code: 'RUN_CANCELLED', message: 'You stopped the local run.', owner: 'replaced' }))
    expect(text()).toContain('You stopped the local run')
    expect(text()).not.toContain('The local run stopped at')
    expect(btn('Fix with your agent')).toBeNull()
  })

  it('the outcome is said once in the live region, and the lines are busy while the check runs', async () => {
    let current = B('deploy-checking')
    const h = fakeHost(() => current)
    await act(async () => root.render(<Live key={++mounts} host={h.host} go={vi.fn()} />))
    await flush()
    expect(el.querySelector('ol.iii-cloud-pipe')?.getAttribute('aria-busy')).toBe('true')
    expect(liveText() ?? '').toBe('')
    // (a different hand-off than the one checking: the stage under the mini chat must not remount and lose what it saw)
    current = B('deploy-passed')
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await flush()
    expect(el.querySelector('ol.iii-cloud-pipe')?.getAttribute('aria-busy')).toBeNull()
    expect(liveText()).toMatch(/passed\.$/)
  })

  it('a run already going when the page opened, ended on the same check and run, is said', async () => {
    const done = B('deploy-passed')
    let current = { ...done, check: { ...done.check!, run: { ...done.check!.run!, status: 'running' as const } } }
    const h = fakeHost(() => current as Status)
    await act(async () => root.render(<Live key={++mounts} host={h.host} go={vi.fn()} />))
    await flush()
    expect(liveText() ?? '').toBe('')
    current = done as typeof current
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await flush()
    expect(liveText()).toMatch(/passed\.$/)
    // Leaving the page clears it.
    await act(async () => root.render(<Live key={++mounts} host={h.host} go={vi.fn()} />))
    await flush()
    expect(liveText() ?? '').toBe('')
  })

  it('what is said follows the title when a check passes with nothing seen running (D-220)', async () => {
    const done = B('deploy-passed')
    const { run, ...rest } = done.check!
    const at = (check: Partial<NonNullable<Status['check']>>) => ({ ...done, check: { ...rest, ...check } }) as Status
    let current = at({
      id: 'k1',
      commit: 'a'.repeat(40),
      ready: false,
      deployable: false,
      run: { ...run!, status: 'running' },
    })
    const h = fakeHost(() => current)
    const next = async (s: Status) => {
      current = s
      await act(async () => void (await hubOf(h.host).refresh(false)))
      await flush()
      return liveText()
    }
    await act(async () => root.render(<Live key={++mounts} host={h.host} go={vi.fn()} />))
    await flush()
    const ended = at({ id: 'k1', commit: 'a'.repeat(40), ready: false, deployable: false, run })
    expect(await next(ended)).toBe('The check ended with problems.')
    // The agent's check of its fix takes the run it already has: the plan's answer first, then the whole.
    const plan = at({ id: 'k2', ready: false, deployable: true, run: null })
    expect(await next(plan)).toBe(`iii cloud's plan accepts ${rest.commit.slice(0, 7)}.`)
    expect(await next(at({ id: 'k2', run: { ...run!, reused: true } }))).toBe(`${rest.commit.slice(0, 7)} passed.`)
  })

  it('a refused Check again (same check and run, none was running) says nothing', async () => {
    const h = fakeHost(B('deploy-passed'))
    await act(async () => root.render(<Live key={++mounts} host={h.host} go={vi.fn()} />))
    await flush()
    await act(async () => hubOf(h.host).checking(1))
    await act(async () => hubOf(h.host).checking(-1))
    await flush()
    expect(liveText() ?? '').toBe('')
  })

  it('a hand-off sent into the chat is said in the live region', async () => {
    await stage(B('deploy-problems'), {
      'iii-cloud::handoff': { id: 'ho', marker: '[m]', reused: true, sent: true, session_id: 's' },
    })
    await act(async () => setLaunch({ kind: 'sent', check: 'x' }))
    expect(liveText()).toContain("Sent to your agent's chat.")
  })

  it('no agent chat in this console: one line says so and what to do instead', async () => {
    const h = fakeHost(B('deploy-problems'))
    ;(h.host as unknown as { chat?: unknown }).chat = undefined
    await act(async () => root.render(<Live key={++mounts} host={h.host} go={vi.fn()} />))
    await flush()
    expect(el.querySelectorAll('.iii-cloud-cs-nochat')).toHaveLength(1)
    expect(text()).toContain('This console has no agent chat')
  })

  it('a hand-off the worker refuses shows its words and opens no chat; an older worker without it still goes', async () => {
    const st = B('deploy-problems')
    const refused = Object.assign(new Error('The agent folder is outside the project.'), {
      code: 'WORKTREE_FAILED',
    })
    const h = await stage(st, { 'iii-cloud::handoff': refused })
    await click(btn('Fix with your agent'))
    await flush()
    expect(text()).toContain('A separate copy of your code could not be prepared')
    expect(h.compose).not.toHaveBeenCalled()
    await click(btn('Dismiss'))
    expect(text()).not.toContain('A separate copy of your code could not be prepared')
    // A timeout is not a refusal: the worker may have registered the hand-off, so the chat still opens.
    const slow = Object.assign(new Error('request timed out'), { code: 'timeout' })
    const t = await stage(st, { 'iii-cloud::handoff': slow })
    await click(btn('Fix with your agent'))
    await flush()
    expect(t.compose).toHaveBeenCalled()
    const missing = Object.assign(new Error('function not found: iii-cloud::handoff'), { code: 'function_not_found' })
    const g = await stage(st, { 'iii-cloud::handoff': missing })
    await click(btn('Fix with your agent'))
    await flush()
    expect(g.compose).toHaveBeenCalled()
  })

  it('a merged pull request does not lock Deploy: it resumes the merged commit, with nothing to merge', async () => {
    const merged = {
      ...pr,
      state: 'MERGED' as const,
      main_moved: true,
      checks: 'failing' as const,
      mergeable: 'CONFLICTING',
    }
    // After the merge the environment's branch head is the merge commit: neither the check's base nor its commit.
    const project = base.project!
    const withHead = {
      ...project,
      cloud_projects: [
        {
          id: 'p1',
          name: 'registry',
          slug: 'registry',
          environments: [{ ...project.environment!, head: 'f'.repeat(40) }],
        },
      ],
    } as unknown as typeof project
    const h = await stage(
      { ...base, project: withHead, check: ready, checks: [], pr: merged },
      { 'iii-cloud::deploy': { id: 'dep-1', number: 1 } },
    )
    expect(text()).not.toContain('Bring fffffff into the check')
    expect(text()).not.toContain('open it first')
    expect(text()).not.toContain("can't be merged yet")
    const go = btn('Deploy to production')
    expect(go?.hasAttribute('disabled')).toBe(false)
    await click(go)
    expect(text()).toContain('already merged')
    await type(el.querySelector('[role=dialog] input'), 'production')
    await confirmDeploy('Deploy')
    expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({ check_id: ready.id, pr: pr.number })
  })

  it('what is live lacks a commit of the folder: the action takes it to production, in one press (R11)', async () => {
    const p = base.project!
    const env = p.environment!
    const mine = { sha: '87a7c60'.padEnd(40, '0'), message: 'Prepare the offers' }
    const live = {
      ...base.deploys[0],
      id: 'dep-live',
      environment_id: env.id,
      outcome: 'ready' as const,
      commit: { sha: ready.commit, message: null },
    }
    const project = {
      ...p,
      checkout: { ...p.checkout, not_served: [mine], unsent: [mine] },
      cloud_projects: [{ ...p.cloud_project!, environments: [{ ...env, head: ready.commit }] }],
    } as typeof p
    for (const pull of [{ ...pr, state: 'MERGED' as const }, null]) {
      const h = await stage(
        { ...base, project, check: { ...ready, commits: [] }, checks: [], pr: pull, deploys: [live], agent: null },
        {
          ...servedBy(live),
          'iii-cloud::handoff': { id: 'h1', marker: 'iii-cloud hand-off h1', delivered: true, session_id: 's1' },
        },
      )
      expect(text()).toContain('Leaves out your commit Prepare the offers, not on GitHub yet')
      expect(btn('Deploy to production') ?? btn('Do it for me')).toBeNull()
      // The press lets it send with no question (D-236), so the page says it, once.
      expect(text().split(PRESS_PUBLISH('your commits'))).toHaveLength(2)
      await click(btn('Publish with your agent'))
      const asked = h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload)
      const target = { path: p.path, cloud_project_id: p.cloud_project!.id, environment_id: env.id }
      expect(asked).toEqual([{ kind: 'ready', pressed: true, target }])
    }
  })

  it('a merged pull request whose deployment is live offers nothing to deploy', async () => {
    const merged = { ...pr, state: 'MERGED' as const }
    const envId = base.project!.environment!.id
    const live = {
      ...base.deploys[0],
      id: 'dep-live',
      environment_id: envId,
      outcome: 'ready' as const,
      pr: pr.number,
      commit: { sha: ready.commit, message: null },
    }
    await stage({ ...base, check: ready, checks: [], pr: merged, deploys: [live] }, servedBy(live))
    expect(text()).toContain('merged and live')
    expect(btn('Deploy to production') ?? btn('Deploy again')).toBeNull()
    expect(text()).toContain('is merged and live: nothing new to deploy')
  })

  it('a merged pull request whose deployment was replaced is not live (it keeps outcome ready)', async () => {
    const merged = { ...pr, state: 'MERGED' as const }
    const envId = base.project!.environment!.id
    const old = {
      ...base.deploys[0],
      id: 'dep-old',
      environment_id: envId,
      outcome: 'ready' as const,
      pr: pr.number,
      commit: { sha: ready.commit, message: null },
    }
    const newer = { ...old, id: 'dep-new', number: 99, pr: null, commit: { sha: 'f'.repeat(40), message: null } }
    await stage({ ...base, check: ready, checks: [], pr: merged, deploys: [newer, old] })
    expect(text()).not.toContain('merged and live')
  })

  it('a pull request that cannot be read (gh signed out) says why in plain words and keeps Merge locked', async () => {
    const pr_error = { code: 'GH_NOT_LOGGED_IN', message: 'gh: not logged in (HTTP 500)\nstderr: x' }
    await stage({ ...base, check: ready, checks: [], pr, pr_error })
    expect(text()).toContain("GitHub isn't signed in on this machine.")
    expect(text()).toContain('Run gh auth login in a terminal')
    expect(text()).not.toContain('stderr')
    expect(btn('Merge and deploy to production…')?.hasAttribute('disabled')).toBe(true)
  })

  it('the production confirmation names the merge, the compose file, the users and that it cannot be undone', async () => {
    await stage({ ...base, check: ready, checks: [], pr })
    await click(btn('Merge and deploy to production…'))
    const dialog = el.querySelector('[role=dialog]')
    expect(dialog?.textContent).toContain(`Merge pull request #${pr.number} and deploy to production?`)
    expect(dialog?.textContent).toContain('serves your users')
    expect(dialog?.textContent).toContain("can't be undone here")
    expect(dialog?.textContent).toContain('Type production to confirm')
  })

  it('what locks Deploy is cut at five like every group, and "Show more" opens the rest', async () => {
    const st = B('deploy-open-problem')
    const p = st.check!.problems.find((x) => x.owner === 'person' && x.severity === 'block')!
    const many = Array.from({ length: 8 }, (_, i) => ({
      ...p,
      id: `p-${i}`,
      title: `Problem number ${i}`,
      detail: `d${i}`,
      line: 10 + i,
    }))
    await stage({ ...st, check: { ...st.check!, problems: many }, handoff_brief: null } as Status)
    expect(title()).toBe('8 problems before dev · 8 are yours')
    expect(youItems()).toHaveLength(5)
    await click(btn('Show 3 more problems'))
    expect(youItems()).toHaveLength(8)
  })

  it('the copy: one decision, "the local run hasn\'t started", tracked by, the checked commit', async () => {
    const st = { ...B('deploy-passed'), check: { ...passed, ready: false, run: null } } as Status
    await stage(st)
    expect(title()).toBe("iii cloud's plan accepts 9c04e7f · the local run hasn't started")
  })
})

describe('the row in evidence: its explanation, how to fix it, and what the machine said', () => {
  const lockRow = () => {
    const s = B('deploy-problems')
    const lock = {
      ...problems.find((p) => p.code === 'LOCK_MISSING')!,
      fix: 'In the worktree, run `iii compose build -f api/worker-compose-prod.yaml` and commit `api/worker-compose-prod.lock`.',
      cloud_code: 'LOCK_NOT_FOUND',
    }
    return { ...s, agent: null, handoff_brief: null, check: { ...s.check!, problems: [lock], run: null } } as Status
  }
  /** No problem of the check: the local run itself failed, and the agent's to fix. */
  const failedRun = () => {
    const r = rcFixing.check!
    return {
      ...rcFixing,
      agent: null,
      handoff_brief: null,
      check: { ...r, problems: [], run: { ...r.run!, status: 'failed' as const } },
    } as Status
  }
  it('by default a blocking plan problem is selected: its explanation, where it locks, and How to fix it', async () => {
    await stage(lockRow())
    expect(foundRows()[0].getAttribute('aria-current')).toBe('true')
    expect(el.querySelector('.iii-cloud-cs-dtag')?.textContent).toBe("Locks Deploy · iii cloud's plan")
    expect(pane()?.closest('li')?.querySelector('.iii-cloud-cs-fname > span')?.textContent).toBe('Lock missing')
    expect(pane()?.textContent).toContain('The compose file has no lock beside it')
    // An agent's row says what the agent will do, in words the person can read.
    expect(pane()?.textContent).toContain('What your agent will do')
    expect(pane()?.textContent).not.toContain('In the worktree')
    // One way: the words, then one secondary button with its faint note. No tabs.
    expect(el.querySelector('[role=tablist]')).toBeNull()
    const ask = btn('Fix with your agent')
    expect(ask?.getAttribute('data-variant')).toBe('secondary')
    expect(ask?.parentElement?.textContent).toContain('fix in the repo · Deploy waits for it')
  })

  it('the fix in words, plainly: every command in Mono and as its own copyable row, above the button', async () => {
    await stage(lockRow())
    const box = pane()?.querySelector('.iii-cloud-cs-fixbody')
    // "In the worktree," is written for the agent: the person reads the sentence from its verb.
    expect(box?.textContent).toContain(
      'Run iii compose build -f api/worker-compose-prod.yaml and commit api/worker-compose-prod.lock.',
    )
    // Both spans are Mono; only the one with a space is a command to copy.
    expect([...(box?.querySelectorAll('p:first-child *') ?? [])].map((x) => x.textContent)).toEqual(
      expect.arrayContaining(['iii compose build -f api/worker-compose-prod.yaml', 'api/worker-compose-prod.lock']),
    )
    const cmds = [...(box?.querySelectorAll('.iii-cloud-cs-cmd') ?? [])]
    expect(cmds.map((x) => x.querySelector('button')?.getAttribute('aria-label'))).toEqual([
      'Copy iii compose build -f api/worker-compose-prod.yaml',
    ])
    const kids = [...(box?.children ?? [])]
    expect(kids.indexOf(cmds[0])).toBeLessThan(kids.indexOf(btn('Fix with your agent')?.parentElement as Element))
  })

  it('what iii cloud said is folded, with its code in Mono', async () => {
    await stage(lockRow())
    const raw = pane()?.querySelector('details')
    expect(raw?.hasAttribute('open')).toBe(false)
    expect(raw?.querySelector('summary')?.textContent).toBe('What iii cloud said')
    expect(raw?.textContent).toContain('LOCK_NOT_FOUND')
  })

  it('the run failure row: what the computer printed is folded, and the fix says to read it', async () => {
    await stage(failedRun(), marker)
    await openRow(agentLines()[0])
    expect(pane()?.querySelector('.iii-cloud-cs-dtag')?.textContent).toBe("Doesn't lock Deploy · local run")
    const raw = [...(pane()?.querySelectorAll('details') ?? [])].find((d) =>
      d.querySelector('summary')?.textContent?.includes('What your computer printed'),
    )
    expect(raw).toBeTruthy()
    expect(raw?.hasAttribute('open')).toBe(false)
    expect(pane()?.textContent).toContain('Read what your computer printed below')
  })
})

describe('the agent fixes item by item', () => {
  const idle = () => ({ ...B('deploy-problems'), agent: null, handoff_brief: null }) as Status

  it('"Fix with your agent" hands over only this item', async () => {
    const h = await stage(idle(), marker)
    const first = foundRows()[0]
    await click(btn('Fix with your agent'))
    await flush()
    expect(handoffs(h)).toHaveLength(1)
    expect(handoffs(h)[0].payload).toMatchObject({ kind: 'ready', problem_ids: [expect.any(String)] })
    expect(first.getAttribute('aria-current')).toBe('true')
  })

  it('the run failure goes by its own name, local_run', async () => {
    const r = rcFixing.check!
    const failed = {
      ...rcFixing,
      agent: null,
      handoff_brief: null,
      check: { ...r, problems: [], run: { ...r.run!, status: 'failed' as const } },
    } as Status
    const h = await stage(failed, marker)
    await openRow(agentLines()[0])
    await click(btn('Fix with your agent'))
    await flush()
    expect(handoffs(h)[0].payload).toMatchObject({ problem_ids: ['local_run'] })
  })

  it('a row the agent has shows its state instead of the button; a row it was not handed still offers it', async () => {
    const s = B('deploy-fixing')
    await stage(s, {}, { openScreen: vi.fn() })
    expect(pane()?.textContent).toContain('Your agent is fixing this')
    expect(btn('Fix with your agent')).toBeNull()
    expect(btn('Open chat')).toBeTruthy()
    // The agent was handed one other item: this row is not in its scope.
    await stage({ ...s, agent: { ...s.agent!, problem_ids: ['some-other-item'] } })
    expect(btn('Fix with your agent')).toBeTruthy()
  })
})

describe('the new layout stacks on a narrow pane', () => {
  it('what it checked, the stage line and the list with its detail are one column', async () => {
    await stage(B('deploy-problems'), {}, { narrow: true })
    expect(el.querySelector('.iii-cloud-cs[data-narrow]')).toBeTruthy()
    expect(el.querySelectorAll('ol.iii-cloud-pipe button')).toHaveLength(3)
    // The findings come first, what it checked under them; the open row's peek is inside its own item.
    const cols = el.querySelector('.iii-cloud-cs-cols')
    expect(cols?.children[0].getAttribute('aria-label')).toBe('What the check found')
    expect(cols?.children[1].classList.contains('iii-cloud-cs-side')).toBe(true)
    expect(cols?.querySelector('li > #iii-cloud-cs-detail')).toBeTruthy()
  })

  it('the steps are the cells of one strip, with no rule between them', async () => {
    await stage(B('deploy-problems'))
    expect(el.querySelectorAll('ol.iii-cloud-pipe > li')).toHaveLength(3)
    expect(el.querySelector('.iii-cloud-pipe-rule')).toBeNull()
  })
})

describe('what it checked', () => {
  it('Commit, Code, Compose file with its Change button, and Checked; the header no longer repeats what goes', async () => {
    const onChange = vi.fn()
    const h = fakeHost(B('deploy-passed'))
    await act(async () => root.render(<Live key={++mounts} host={h.host} go={vi.fn()} onChange={onChange} />))
    await flush()
    const facts = el.querySelector('.iii-cloud-cs-facts')
    expect([...(facts?.querySelectorAll('dt') ?? [])].map((d) => d.textContent)).toEqual([
      'Commit',
      'Code',
      'Compose file',
      'Engine',
      'Checked',
    ])
    expect(facts?.textContent).toContain('api/worker-compose-prod.yaml')
    expect(el.querySelector('.cl-pagehead .iii-cloud-cs-sub')?.textContent ?? '').not.toContain(
      'api/worker-compose-prod.yaml',
    )
    const change = [...(facts?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Change')
    await click(change)
    expect(onChange).toHaveBeenCalledWith(change)
  })

  it('while the check runs, Checked says when it started', async () => {
    await stage(B('deploy-checking'))
    expect(el.querySelector('.iii-cloud-cs-facts')?.textContent).toMatch(/Checkedstarted \d\d:\d\d/)
  })

  it('nothing found while the check runs is said in the list', async () => {
    const s = B('deploy-checking')
    await stage({ ...s, agent: null, check: { ...s.check!, problems: [] } } as Status)
    expect(region('What the check found')?.textContent).toContain('Nothing found so far; the local run may add some.')
  })
})

describe('the check page: counts per environment, and the run an earlier check carries', () => {
  it("a check of one environment does not make another's screen say Checking or turn its Deploy off", async () => {
    const s = B('deploy-passed')
    const h = await stage(s)
    await act(async () => hubOf(h.host).checking(1, 'e-other'))
    expect(title()).toMatch(PASSED)
    expect(deployButton()?.hasAttribute('disabled')).toBe(false)
    await act(async () => hubOf(h.host).checking(1, s.check!.environment_id))
    expect(title()).toMatch(/^Checking /)
    await act(async () => {
      hubOf(h.host).checking(-1, 'e-other')
      hubOf(h.host).checking(-1, s.check!.environment_id)
    })
  })

  // A check made without a run carries the newest run of its commit: here a failed run of an earlier check.
  const carried = (status: 'failed' | 'running') => {
    const s = { ...B('deploy-passed'), agent: null, handoff_brief: null } as Status
    return {
      ...s,
      check: {
        ...passed,
        id: 'chk-quick',
        ready: false,
        run: {
          ...passed.run!,
          check_id: 'chk-earlier',
          status,
          finished_at: status === 'running' ? null : passed.run!.finished_at,
          error:
            status === 'failed'
              ? {
                  stage: 'release' as const,
                  code: 'RELEASE_FAILED',
                  message: 'pnpm db:migrate exited 1',
                  owner: 'person' as const,
                }
              : null,
        },
      },
    } as Status
  }

  it("a failed run of an earlier check shows its failure and Run again, and the deploy dialog does not say it hasn't run", async () => {
    const h = await stage(carried('failed'))
    expect(lineOf('Local run').textContent).toContain('Stopped at')
    await openStage('Local run')
    await click(btn('Run again'))
    expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::check', payload: { run: true, from_page: true } })
    await stage(carried('failed'))
    const dialog = await confirmation()
    expect(dialog?.textContent).toContain('the local run failed at')
    expect(dialog?.textContent).not.toContain("hasn't run")
  })

  it('a running run of an earlier check shows Stop, which cancels that run by its id', async () => {
    const s = carried('running')
    const h = await stage(s, { 'iii-cloud::check::cancel': {} })
    await openStage('Local run')
    await click(btn('Stop the local run'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::check::cancel')?.payload).toEqual({ run_id: s.check!.run!.id })
  })
})

describe('the check as a place of its own', () => {
  const findingsOf = (warns: number, notes: number): Status => {
    const s = B('deploy-passed')
    const mk = (i: number, severity: 'warn' | 'info') => ({
      id: `f${i}`,
      source: 'cloud_plan' as const,
      code: severity === 'warn' ? 'SOME_WARNING' : 'SOME_NOTE',
      cloud_code: null,
      severity,
      owner: 'none' as const,
      title: severity === 'warn' ? `Warning number ${i}` : `Note number ${i}`,
      detail: `The detail of ${i}`,
      file: 'worker-compose.yaml',
      line: 10 + i,
      excerpt: null,
      fix: null,
    })
    const ps = [
      ...Array.from({ length: warns }, (_, i) => mk(i + 1, 'warn')),
      ...Array.from({ length: notes }, (_, i) => mk(i + 100, 'info')),
    ]
    return { ...s, agent: null, check: { ...s.check!, problems: ps } } as Status
  }

  it('names itself Check, says the verdict under it, and keeps the way it ran as a card of steps', async () => {
    await stage(B('deploy-passed'))
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe('Check')
    expect(el.querySelector('.cl-pagehead .cl-pill')?.textContent).toBe('Passed')
    expect(title()).toMatch(PASSED)
    const steps = [...el.querySelectorAll('ol.iii-cloud-pipe button')]
    expect(steps.map((b) => b.querySelector('.iii-cloud-pipe-name')?.textContent)).toEqual([
      "iii cloud's plan",
      'Local run',
      'Deploy to dev',
    ])
    expect(steps.map((b) => b.querySelector('.iii-cloud-pipe-time')?.textContent)).toEqual([
      'done · 3.0s',
      'passed · 41.0s',
      'waits for you',
    ])
    // Its cards, in order: what it found, what it checked, the secrets and variables.
    const names = [...el.querySelectorAll('.iii-cloud-cs [role=region]')].map((r) => r.getAttribute('aria-label'))
    // (With nothing found, the stage in trouble, or the first, is open above them.)
    expect(names.filter((n) => n !== 'Stage').slice(0, 2)).toEqual(['What the check found', 'What it checked'])
    expect(region('What it checked')?.querySelector('a')?.textContent).toContain('Open on GitHub')
  })

  it('a commit that already serves the environment waits for nobody; deploying it again stays possible (D-138)', async () => {
    const s = B('deploy-passed')
    const c = s.check as NonNullable<Status['check']>
    const live = {
      ...failedDeploy,
      id: 'dep-1',
      number: 1,
      environment_id: c.environment_id,
      check_id: null,
      commit: { sha: c.commit, message: null },
      outcome: 'ready',
      status: 'ready',
      error: null,
      failure: null,
    } as unknown as Status['deploys'][number]
    // Checked again after it went live, by the plan alone.
    for (const check of [c, { ...c, ready: false, deployable: true, run: null }]) {
      await stage({ ...s, check, deploys: [live] }, servedBy(live))
      const times = [...el.querySelectorAll('ol.iii-cloud-pipe .iii-cloud-pipe-time')].map((b) => b.textContent)
      expect(times.at(-1)).toBe('live · #1')
      expect(el.querySelector('.cl-pagehead .cl-pill')?.textContent).toBe('Live')
      expect(title()).toBe(`${c.commit.slice(0, 7)} is live in dev · deployment #1`)
      expect(text()).not.toContain('Not everything was checked here')
      // Nothing to publish: no button that says so, and the one that stays is not strong (R14).
      expect(btn('Deploy to dev')).toBeNull()
      expect(btn('Deploy again')?.getAttribute('data-variant')).toBe('secondary')
    }
  })

  it('all of production is live: the page says so, and has no strong button to deploy (R14)', async () => {
    const p = base.project!
    const env = p.environment!
    const live = {
      ...base.deploys[0],
      id: 'dep-live',
      number: 4,
      environment_id: env.id,
      outcome: 'ready' as const,
      commit: { sha: ready.commit, message: null },
    }
    const project = {
      ...p,
      checkout: { ...p.checkout, not_served: [], unsent: [] },
      cloud_projects: [{ ...p.cloud_project!, environments: [{ ...env, head: ready.commit }] }],
    } as typeof p
    const check = { ...ready, commits: [] }
    await stage({ ...base, project, check, checks: [], pr: null, deploys: [live], agent: null }, servedBy(live))
    expect(text()).toContain('Nothing to deploy: all of main is live.')
    expect(text()).not.toContain('Deploy it here')
    const strong = [...el.querySelectorAll('.cl-pagehead button[data-variant=primary]')]
    expect([strong.map((b) => b.textContent), btn('Deploy to production')]).toEqual([['See deployment #4'], null])
    await click(btn('Deploy again'))
    expect(el.querySelector('[role=dialog]')).toBeTruthy()
  })

  it('with more than a few findings: a pill per kind with its count and a find box narrow the list', async () => {
    await stage(findingsOf(6, 16))
    expect(countOf('What the check found')).toBe('22')
    const pills = () => [...el.querySelectorAll('.cl-ftab')]
    expect(pills().map((p) => p.textContent)).toEqual(['All22', 'Locks Deploy0', 'Warnings6', 'Notes16'])
    // Five of a group, then Show more; and the first warning is the one in evidence.
    expect(foundRows().filter((r) => r.querySelector('.cl-stamp[data-tone=warn]'))).toHaveLength(5)
    expect(btn('Show 1 more warning')).toBeTruthy()
    expect(btn('Show 11 more notes')).toBeTruthy()
    expect(pane()?.closest('li')?.textContent).toContain('Warning number 1')
    expect(pane()?.textContent).toContain('1 of 6')
    await click(pills()[3])
    expect(foundRows().every((r) => r.querySelector('.cl-stamp:not([data-tone])'))).toBe(true)
    // The word narrows it more, and what is picked then is a note.
    await type(el.querySelector('input[aria-label="Find in the findings"]'), 'number 107')
    expect(foundRows().map((r) => r.querySelector('.iii-cloud-cs-fname')?.firstElementChild?.textContent)).toEqual([
      'Note number 107',
    ])
    expect(foundRows().map(whereOf)).toEqual(['worker-compose.yaml:117'])
    // The header still counts them all; nothing narrowed hides what is not shown from the count.
    expect(countOf('What the check found')).toBe('22')
  })

  it('with few findings: the sum in the header, and no filters', async () => {
    await stage(findingsOf(2, 1))
    expect(el.querySelector('.cl-ftab')).toBeNull()
    expect(region('What the check found')?.textContent).toContain('None of them locks Deploy')
  })

  it('a step of the line opens its stage beside the findings', async () => {
    await stage(findingsOf(2, 1))
    await openStage('Local run')
    expect(pane()?.textContent).toContain('Local run')
    expect(stageCard('Local run')?.getAttribute('aria-pressed')).toBe('true')
  })
})

describe('your agent doing it for you', () => {
  const fixing = () => B('deploy-fixing')

  it('is a window over the page, with its steps and Stop; "Your agent is on it" takes the place of "Do it for me"', async () => {
    await stage(fixing())
    const w = region('Your agent') as HTMLElement
    expect(w.className).toBe('iii-cloud-mini')
    expect(w.querySelector('.iii-cloud-mini-head')?.textContent).toMatch(/^Your agent.*Working· \d+ min/)
    expect([...w.querySelectorAll('.iii-cloud-steps > li')].map((s) => s.getAttribute('data-state'))).toEqual([
      'done',
      'now',
      'next',
    ])
    expect(btn('Do it for me')).toBeNull()
    expect(btn('Your agent is on it')?.getAttribute('aria-pressed')).toBe('true')
    // The page stays whole under it.
    expect(region('What the check found')).toBeTruthy()
    expect(btn('Check again')).toBeTruthy()
  })

  it("is made small, a pill with the step going on; the head's button or the pill opens it again", async () => {
    await stage(fixing())
    await click(btn('Minimize'))
    expect(region('Your agent')).toBeNull()
    expect(el.querySelector('.iii-cloud-mini-pill')?.textContent).toBe('Working · step 2 of 3')
    expect(btn('Your agent is on it')?.getAttribute('aria-pressed')).toBe('false')
    await click(el.querySelector('.iii-cloud-mini-pill'))
    expect(region('Your agent')).toBeTruthy()
    await click(btn('Minimize'))
    await click(btn('Your agent is on it'))
    expect(region('Your agent')).toBeTruthy()
  })

  it('"Do it for me" says it as the window does, and says whether it asks before it deploys', async () => {
    const s = fixing()
    const auto = (may_deploy: boolean) =>
      ({
        ...s,
        agent: { ...s.agent!, kind: 'auto' as const },
        handoff_brief: {
          ...s.handoff_brief!,
          kind: 'auto' as const,
          auto: { mode: 'test' as const, may_deploy, may_fill: true },
        },
      }) as Status
    await stage(auto(false))
    const w = region('Your agent, doing it for you') as HTMLElement
    expect(w.querySelector('.iii-cloud-mini-head')?.textContent).toMatch(/^Your agent.*Working· \d+ min/)
    expect(
      [...w.querySelectorAll('.iii-cloud-steps > li b, .iii-cloud-steps-text > span:first-child')].map(
        (x) => x.textContent,
      ),
    ).toContain('Set the values it can')
    expect((w.querySelector('input[type=checkbox]') as HTMLInputElement).checked).toBe(true)
    await stage(auto(true))
    expect(
      (region('Your agent, doing it for you')?.querySelector('input[type=checkbox]') as HTMLInputElement).checked,
    ).toBe(false)
    expect(region('Your agent, doing it for you')?.textContent).toContain('Deploy to dev')
  })

  it('what only needs a word stays a bar: a message to send', async () => {
    const s = fixing()
    await stage({ ...s, agent: { ...s.agent!, state: 'starting', session_id: null, draft: true } })
    expect(region('Your agent')?.className).toContain('iii-cloud-cs-agent')
    expect(el.querySelector('.iii-cloud-mini')).toBeNull()
  })
})

describe('what the page does not promise, or hide', () => {
  const ended = (record: object) =>
    ({ kind: 'check', id: 'chk-d1', terminal: true, summary: '', record }) as ChangeEvent

  it('auto_fix starts for a failed run that only run.error names (no problem for it)', async () => {
    const h = await stage({ ...B('deploy-checking'), auto_fix: true }, marker)
    const error = {
      stage: 'release' as const,
      code: 'RELEASE_FAILED',
      message: 'db:migrate exited with 1.',
      owner: 'agent' as const,
    }
    await fire(h, ended({ ...found, problems: [], run: { ...found.run!, error } }))
    await flush()
    expect(handoffs(h)).toHaveLength(1)
    expect(handoffs(h)[0]).toMatchObject({ payload: { kind: 'ready', check_id: 'chk-d1' } })
  })

  it('a filter left from a long list does not hide the blocker once the list is short', async () => {
    const h = await stageLive({ ...rcFixing, handoff_brief: null })
    await click([...el.querySelectorAll('.cl-ftab')].find((t) => t.textContent?.startsWith('Notes')))
    expect(foundRows()).toHaveLength(1)
    const keep = ['ENGINE_SECTION_IGNORED', 'BUN_NO_LOCK', 'LOCAL_CONFIG_NOT_SET', 'RELEASE_IN_CI']
    await h.show({
      ...rcFixing,
      handoff_brief: null,
      check: { ...rcFixing.check!, problems: rcFixing.check!.problems.filter((p) => keep.includes(p.code)) },
    })
    expect(foundRows().length).toBeLessThan(6)
    expect(foundRows().some((r) => r.textContent?.includes('BUN_NO_LOCK'))).toBe(true)
  })

  it('a row that does not lock Deploy says deploying does not wait for it', async () => {
    const note = { ...rights, code: 'LOCAL_ENGINE_VERSION', severity: 'block' as const }
    await stage({ ...B('deploy-passed'), check: { ...passed, ready: false, problems: [note] }, handoff_brief: null })
    const ask = btn('Fix with your agent')
    expect(ask?.parentElement?.textContent).toContain("deploying doesn't wait for it")
    expect(ask?.parentElement?.textContent).not.toContain('Deploy waits for it')
  })
})
