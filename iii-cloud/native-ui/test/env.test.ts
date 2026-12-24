/** One environment: the moment something began, what was true then, and what a person does about it. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, paths, hold as press, read, tagged, type Worker, worker } from './fake'
import { at, deployment, HOUR, type Json, MINUTE, NOW, status, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(id: string, w: Worker = worker(world()), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('env', { id })
  await host.tick(200)
  return w
}
const there = (tag: string) => tagged(host, tag).length > 0
const hold = (tag: string, ms?: number) => press(host, tag, ms)
const said = () => host.toasts.map((t) => t.text)

describe('something that fails', () => {
  it('opens at the moment it began, with what was true then', async () => {
    await open('cour-prod')
    // The bar says whose it is, once.
    expect(host.prop('env', 'title')).toBe('courier')
    expect(read(host, 'state')).toEqual([
      'production',
      'Failing since',
      'for 1 h 2 min',
      'tracker keeps running out of memory',
    ])
    expect(host.prop('requests', 'selected')).toBe(7)
    expect(read(host, 'f-requests')).toEqual(['60', 'failed of 1,151'])
    expect(read(host, 'f-memory')).toEqual(['99%', 'of 1 GiB, tracker'])
    expect(read(host, 'f-serving')).toEqual(['#57', 'for 16 min'])
    expect(read(host, 'change')).toEqual([
      '#57 went live 16 minutes before it began',
      'Keep the route history in memory · Leo',
    ])
    expect(read(host, 'log')).toEqual([
      'THE LOG THEN',
      'Open the log',
      'Reached heap limit, JavaScript heap out of memory',
      'tracker · error',
    ])
  })

  it('goes to another moment with a tap on a bar, and back to now', async () => {
    await open('cour-prod')
    await host.select('requests:failed', 2)
    expect(read(host, 'f-serving')[0]).toBe('#56')
    expect(read(host, 'f-requests')[1]).toBe('requests, none failed')
    expect(read(host, 'log')).toContain('It said nothing in this time')
    await host.press('to-now')
    await host.tick(100)
    expect(host.prop('requests', 'selected') ?? null).toBeNull()
    expect(read(host, 'log')[2]).toBe('GET /parcels/7731 200 in 84 ms')
  })

  it('reads the log as a log: the newest on top', async () => {
    await open('cour-prod')
    await host.press('to-now')
    await host.tick(100)
    const text = JSON.stringify(host.find('log'))
    const times = [...text.matchAll(/"at":(\d+)/g)].map((m) => Number(m[1]))
    expect(times.length).toBeGreaterThan(3)
    expect(times).toEqual([...times].sort((a, b) => b - a))
  })

  it('opens at the moment it is asked for', async () => {
    host = await app(worker(world()))
    await host.mount('env', { id: 'cour-prod', at: at(0, 13, 5) })
    await host.tick(200)
    expect(host.prop('requests', 'selected')).toBe(3)
  })
})

describe('going back', () => {
  const POST = '/teams/team-acme/environments/cour-prod/deployments/dep-cour-prod-56/rollback'
  it('is held, not tapped', async () => {
    const w = await open('cour-prod')
    await host.press('back:cour-prod')
    expect(said()).toEqual(['Press and hold: this changes production'])
    await hold('back:cour-prod', 300)
    expect(w.cloud.writes).toEqual([])
    await hold('back:cour-prod')
    expect(w.cloud.writes.map((x) => [x.method, x.path])).toEqual([['POST', POST]])
    expect(said()[1]).toBe('#56 is coming back. #57 serves until it is live.')
  })

  it('leaves when the finger moves away', async () => {
    const w = await open('cour-prod')
    await host.hold('back:cour-prod', ['start'])
    await host.tick(200)
    await host.hold('back:cour-prod', ['out'])
    await host.tick(2000)
    await host.hold('back:cour-prod', ['cancel'])
    expect(w.cloud.writes).toEqual([])
  })

  it('sends nothing when what was on the screen moved, and says what did', async () => {
    const w = await open('cour-prod')
    // Somebody else sent #58, a second ago.
    w.cloud.deployments['cour-prod'].unshift(
      deployment({
        n: 58,
        env: 'cour-prod',
        asked: NOW,
        by: 'Mira',
        sha: 'ffff',
        message: 'Fix it',
        status: 'in_progress',
      }),
    )
    await hold('back:cour-prod')
    expect(w.cloud.writes).toEqual([])
    expect(said()).toEqual(['#58 is on its way. Nothing was sent.'])
    await host.tick(500)
    expect(there('back:')).toBe(false)
  })

  it('sends nothing when it can’t read what serves', async () => {
    const w = await open('cour-prod')
    w.cloud.refused['cour-prod/deployments'] = { status: 503, code: 'DOWN', message: 'x' }
    await hold('back:cour-prod')
    expect(w.cloud.writes).toEqual([])
    expect(said()).toEqual(['Couldn’t go back to #56: iii cloud has a problem of its own'])
  })

  it('waits while nobody knows whether it was done, at every door, and says for how long', async () => {
    const w = await open('cour-prod')
    // The change is not taken before the answer is lost, as far as anybody sees.
    w.more['iii-cloud::api::write'] = (p) => {
      w.cloud.writes.push({ method: 'POST', path: String(p.path), key: p.idempotency_key, body: null })
      throw new HostError('timeout', 'x')
    }
    await hold('back:cour-prod')
    expect(said()[0]).toBe('No answer about going back to #56. It may have gone through.')
    await host.tick(200)
    const waits = 'No answer yet. Looking for up to 3 minutes.'
    expect([host.prop('back:cour-prod', 'text'), host.prop('back:cour-prod', 'enabled')]).toEqual([waits, false])
    expect(read(host, 'steps')).toContain(waits)
    await host.mount('back', { env: 'cour-prod' })
    await host.tick(300)
    expect([host.prop('hold-back', 'text'), host.prop('hold-back', 'enabled')]).toEqual([waits, false])
    expect(w.cloud.writes).toHaveLength(1)
  })

  it('takes a new key once it was refused', async () => {
    const w = await open('cour-prod')
    const keys: unknown[] = []
    w.more['iii-cloud::api::write'] = (p) => {
      keys.push(p.idempotency_key)
      return { status: 409, body: { error: { code: 'BUSY', message: 'Another deploy runs.' } } }
    }
    await hold('back:cour-prod')
    expect(said()).toEqual(['Couldn’t go back to #56: Another deploy runs'])
    await host.tick(200)
    await hold('back:cour-prod')
    expect(new Set(keys).size).toBe(2)
  })
})

describe('one that is stopped', () => {
  it('starts with a tap when it isn’t production', async () => {
    const w = await open('cour-stg')
    expect(read(host, 'trouble')).toEqual(['It is stopped'])
    await host.press('start')
    await host.tick(200)
    expect(w.cloud.writes.map((x) => x.path)).toEqual(['/teams/team-acme/environments/cour-stg/machines/start'])
    expect(said()).toEqual(['courier staging is starting'])
    expect(read(host, 'trouble')).toEqual(['It is well'])
  })
  it('is held when it is', async () => {
    const w = worker(world())
    Object.assign(w.cloud.projects[1].envs[0], { status: 'stopped', health: 'stopped' })
    w.cloud.deployments['supp-prod'] = w.cloud.deployments['supp-prod'].filter((d) => d.current)
    await open('supp-prod', w)
    await host.press('start')
    expect(w.cloud.writes).toEqual([])
    await hold('start')
    expect(w.cloud.writes).toHaveLength(1)
  })
  it('sends to an owner of the team what only an owner can start, and never says why', async () => {
    const w = worker(world())
    const stopped = { status: 'stopped', health: 'stopped', more: { stopped_for: { reason: 'the-reason' } } }
    Object.assign(w.cloud.projects[0].envs[1], stopped)
    await open('cour-stg', w)
    expect(read(host, 'trouble')).toEqual(['It is stopped. Ask an owner of the team'])
    expect(there('start')).toBe(false)
    expect(read(host).join(' ')).not.toContain('the-reason')
  })
  it('shows the owner’s answer, not the reason, when it is refused', async () => {
    const w = worker(world())
    w.more['iii-cloud::api::write'] = () => ({
      status: 402,
      body: { error: { code: 'X', message: 'The reason nobody should read here' } },
    })
    await open('cour-stg', w)
    await host.press('start')
    expect(said()).toEqual(['Couldn’t start courier staging: Ask an owner of the team'])
  })
})

describe('handing it to an agent', () => {
  const able = (more: Partial<Worker> = {}): Worker =>
    worker(world(), { without: new Set(['iii-cloud::clone']), ...more })
  it('isn’t offered by a worker that can’t', async () => {
    await open('cour-prod')
    expect(there('hand')).toBe(false)
  })
  it('asks how far it may go, and says what is on the screen', async () => {
    await open('cour-prod', able())
    await host.press('hand')
    await host.tick(100)
    const sheet = read(host, 'hand-sheet')
    expect(sheet[0]).toBe('It gets 6 restarts, 321 requests that failed and what #57 changed.')
    for (const line of [
      'Explain it',
      'Reads, changes nothing',
      'Fix it and show me',
      'Prepares, you deploy it',
      'Hold to fix production',
    ])
      expect(sheet).toContain(line)
    expect(called(host, 'iii-cloud::handoff')).toEqual([])
    await host.press('hand:prepare')
    await host.tick(100)
    expect(called(host, 'iii-cloud::handoff')).toEqual([
      {
        kind: 'live_fix',
        environment_id: 'cour-prod',
        intent: 'fix',
        reach: 'prepare',
        text: 'tracker keeps running out of memory\ncourier production. Find out why and fix it.',
        moment: {
          from: new Date(at(0, 14, 10)).toISOString(),
          to: expect.stringMatching(/^2026-12-18T18:12:00/),
          deployment_id: 'dep-cour-prod-57',
          worker: 'tracker',
        },
      },
    ])
    // Its chat began by itself: what the person sees next is the agent at work.
    expect([host.chats, host.deck[host.deck.length - 1]]).toMatchObject([
      [],
      { name: 'agent', params: { id: 'hand-1' } },
    ])
  })
  it('lets it into production only when that is held', async () => {
    await open('cour-prod', able())
    await host.press('hand')
    await host.press('hand:production')
    expect(called(host, 'iii-cloud::handoff')).toEqual([])
    await hold('hand:production')
    expect(called(host, 'iii-cloud::handoff')).toMatchObject([{ reach: 'production', intent: 'fix' }])
  })
  it('has no such step where nothing is production', async () => {
    const w = able()
    w.cloud.projects[2].envs[1].health = 'down'
    await open('shop-stg', w)
    await host.press('hand')
    expect(tagged(host, 'hand:')).toEqual(['look', 'prepare'])
    expect(read(host, 'hand-sheet')).toContain('Fix it and deploy it')
  })
  const NO_FOLDER = {
    'iii-cloud::handoff': () => {
      throw new HostError('NO_FOLDER', 'courier has no folder here')
    },
  }
  it('offers to bring the code when it isn’t here, then goes on', async () => {
    const w = able({ without: new Set(), more: { ...NO_FOLDER } })
    w.status = status({ folders: [] })
    await open('cour-prod', w, {})
    await host.press('hand')
    await host.press('hand:look')
    await host.tick(200)
    expect(host.deck[host.deck.length - 1]?.name).toBe('code')
    const path = String(host.prop('path', 'value'))
    expect(path).toMatch(/\/courier$/)
    w.more = {}
    await host.press('bring')
    await host.tick(300)
    expect(called(host, 'iii-cloud::clone')).toEqual([
      { repository: 'acme/courier', path, cloud_project_id: expect.any(String) },
    ])
    expect(called(host, 'iii-cloud::handoff')).toHaveLength(2)
    expect(host.deck.map((p) => p.name)).toEqual(['env', 'agent'])
  })
  it('says where the code is when the agent didn’t start, and tries only that again', async () => {
    const w = able({ without: new Set(), more: { ...NO_FOLDER } })
    await open('cour-prod', w, {})
    await host.press('hand')
    await host.press('hand:look')
    await host.tick(200)
    w.more['iii-cloud::clone'] = () => ({ path: '/home/ana/code/courier', already_there: true })
    await host.press('bring')
    await host.tick(300)
    expect(read(host, 'is-here')).toEqual(['It was already in /home/ana/code/courier. Nothing in it changed.'])
    expect(read(host, 'clone-failed')[0]).toContain('No agent was started')
    expect(there('bring')).toBe(false)
    w.more = {}
    await host.press('start')
    await host.tick(300)
    expect(called(host, 'iii-cloud::clone')).toHaveLength(1)
    expect(host.deck.map((p) => p.name)).toEqual(['env', 'agent'])
  })
  it('says why the code didn’t come, in the page, and keeps the folder typed', async () => {
    const w = able({ without: new Set(), more: { ...NO_FOLDER } })
    await open('cour-prod', w, {})
    await host.press('hand')
    await host.press('hand:look')
    await host.tick(200)
    w.more['iii-cloud::clone'] = () => {
      throw new HostError(
        'CLONE_FAILED',
        'There is already a folder at /home/ana/code/courier. Use it, or pick another path.',
      )
    }
    await host.type('path', '~/code/courier')
    await host.press('bring')
    await host.tick(100)
    expect(read(host, 'clone-failed')).toEqual(['Something else is in ~/code/courier already. Write another folder.'])
    expect(host.prop('path', 'value')).toBe('~/code/courier')
    expect(called(host, 'iii-cloud::handoff')).toHaveLength(1)
  })
  it('has no button for it where the worker can’t bring it', async () => {
    await open('cour-prod', able({ more: { ...NO_FOLDER } }), {})
    await host.press('hand')
    await host.press('hand:look')
    await host.tick(200)
    expect(read(host, 'no-clone')[0]).toBe('courier has no folder on this computer')
    expect(there('bring')).toBe(false)
  })
})

describe('with room', () => {
  it('has every row of the day on one clock, and the workers beside them', async () => {
    await open('cour-prod', worker(world()), { env: DESK })
    const day = read(host, 'day')
    for (const row of ['Changes', 'Requests', 'How fast', 'app', 'live', 'Log problems']) expect(day).toContain(row)
    expect(read(host, 'workers')).toEqual([
      'WORKERS NOW',
      'api',
      'ready',
      'notify',
      'ready',
      'tracker',
      'restarted 6 times',
    ])
    await host.press('env:shop-prod')
    await host.tick(200)
    expect(read(host, 'trouble')).toEqual(['#214 is going live'])
    expect(host.deck).toHaveLength(1)
  })
  it('walks from one thing that happened to the next on a fold', async () => {
    await open('cour-prod', worker(world()), { env: FOLD })
    expect(read(host, 'walk')).toEqual(['Before,', '#57 went live', 'After,', 'tracker restarted'])
    await host.press('to-before')
    await host.tick(100)
    expect(host.prop('requests', 'selected')).toBe(6)
    await host.press('to-after')
    await host.tick(100)
    expect(host.prop('requests', 'selected')).toBe(7)
  })
})

describe('its stream', () => {
  it('is one, of the environment on the screen, and closed when it leaves', async () => {
    const w = await open('cour-prod')
    const follows = () => called(host, 'iii-cloud::stream::follow')
    expect(follows()).toMatchObject([{ environment_id: 'cour-prod', kind: 'machines' }])
    await host.env({ visible: false })
    await host.tick(100)
    expect(called(host, 'iii-cloud::stream::unfollow')).toEqual([{ follow_id: follows()[0].follow_id }])
    await host.env({ visible: true })
    await host.tick(100)
    expect(follows()).toHaveLength(2)
    // What it says is a reason to read again, and only of this environment.
    const n = () => paths(host).filter((p) => p.endsWith('cour-prod/health')).length
    const before = n()
    w.cloud.projects[0].envs[0].looping = []
    await host.emitObserved('iii-cloud::on-stream', { follow_id: String(follows()[1].follow_id), type: 'snapshot' })
    await host.tick(200)
    expect(n()).toBe(before + 1)
  })
  it('goes on without one where it can’t be opened', async () => {
    const w = worker(world())
    w.more['iii-cloud::stream::follow'] = () => {
      throw new HostError('RATE_LIMITED', 'too many streams')
    }
    await open('cour-prod', w)
    expect(read(host, 'trouble')).toEqual(['tracker keeps running out of memory'])
    expect(host.toasts).toEqual([])
    const before = paths(host).length
    await host.tick(MINUTE)
    expect(paths(host).length).toBeGreaterThan(before)
  })
})

describe('the log', () => {
  it('comes folded where the worker can, with what is new', async () => {
    const w = worker(world(), { without: new Set() })
    w.more['iii-cloud::logs::said'] = () => ({
      read: 412,
      whole: { problems: true, others: true },
      capped: {
        at: new Date(NOW - HOUR).toISOString(),
        reason: 'lines',
        message: 'It has more lines than one call reads.',
      },
      groups: [
        said1({
          id: 'a',
          say: 'started, {0} routes',
          holes: [{ kind: 'number', distinct: 1, new: [], values: [{ value: '0', count: 6 }] }],
          level: 'info',
          count: 6,
          state: 'same',
        }),
        said1({ id: 'b', say: 'Reached heap limit', level: 'error', count: 6, state: 'new' }),
      ],
    })
    await open('cour-prod', w)
    expect(read(host, 'log')).toEqual(
      expect.arrayContaining(['the newest lines only', 'Reached heap limit', 'tracker · error · 6 times', 'new']),
    )
    expect(paths(host).some((p) => p.endsWith('/logs'))).toBe(false)
  })
  it('takes out of a stranger’s words what would turn the screen around', async () => {
    const w = worker(world(), { without: new Set() })
    w.more['iii-cloud::logs::said'] = () => ({
      read: 1,
      whole: { problems: true, others: true },
      groups: [
        said1({
          id: 'a',
          say: '\u001b[31mleft\u001b[0m \u202egnp.{0}',
          holes: [{ kind: 'text', distinct: 1, new: [], values: [{ value: 'a\u200bb', count: 1 }] }],
          level: 'error',
          count: 1,
          state: 'new',
        }),
      ],
    })
    await open('cour-prod', w)
    expect(read(host, 'log')).toContain('left gnp.ab')
  })
  it('says why it couldn’t be read, and the page goes on', async () => {
    const w = worker(world())
    w.cloud.refused['/logs'] = { status: 403, code: 'FORBIDDEN', message: 'x' }
    await open('cour-prod', w)
    expect(read(host, 'log')).toContain('Couldn’t read the log: Your role in the team doesn’t allow it')
    expect(read(host, 'f-requests')).toHaveLength(2)
  })
})
const said1 = (more: Json): Json => ({
  worker: 'tracker',
  source: 'worker',
  sample: { at: new Date(NOW - MINUTE).toISOString(), text: 'x' },
  holes: [],
  first: new Date(NOW - HOUR).toISOString(),
  last: new Date(NOW - MINUTE).toISOString(),
  buckets: [],
  ...more,
})

describe('what is gone or never was', () => {
  it('says that a deleted one isn’t here', async () => {
    await open('nope')
    expect(read(host, 'gone')[0]).toBe('It isn’t here any more')
  })
  it('says how the first version gets there', async () => {
    const w = worker(world())
    w.cloud.deployments['shop-dev'] = []
    await open('shop-dev', w)
    expect(read(host, 'trouble')).toEqual(['Nothing was deployed here yet'])
    expect(read(host, 'never')).toEqual(['Push to dev, and its first version goes up here.'])
    expect(there('requests')).toBe(false)
  })
  it('does not draw requests nobody counted', async () => {
    await open('docs-prod')
    expect(read(host, 'uncounted')).toHaveLength(1)
    expect(there('requests')).toBe(false)
  })
})
