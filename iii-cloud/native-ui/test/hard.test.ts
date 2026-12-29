/** The states that hurt: nobody signed in, nothing made, too much of it, names too long. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, paths, read, tagged, type Worker, worker } from './fake'
import { crowd, type Json, MINUTE, status, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(w: Worker, options: Parameters<typeof app>[1] = {}, page = 'root') {
  host = await app(w, options)
  await host.mount(page)
  await host.tick(200)
}
const connection = (more: Json): Json => status({ connection: { ...(status().connection as Json), ...more } })
const out = connection({ status: 'signed_out', user: null, teams: [] })
const WIDTHS = [{}, { env: FOLD }, { env: DESK }]

describe('nobody signed in', () => {
  it('asks iii cloud nothing, and signs in with a code that shows by itself', async () => {
    const w = worker(world(), { status: out })
    await open(w)
    expect(read(host, 'signed-out')[0]).toBe('Sign in to iii cloud')
    expect(paths(host)).toEqual([])
    w.status = connection({
      status: 'waiting',
      teams: [],
      device: {
        user_code: 'ABCD-1234',
        verification_uri: 'https://cloud.example/device',
        expires_at: '2026-12-18T18:27:00Z',
      },
    })
    await host.press('sign-in')
    await host.tick(200)
    expect(called(host, 'iii-cloud::connect')).toEqual([{ method: 'browser' }])
    expect(read(host, 'user-code').join('')).toBe('ABCD1234')
    // Read as one, and copied as it is typed.
    expect(host.prop('user-code', 'a11yLabel')).toBe('Your code is A B C D 1 2 3 4')
    // Under its title, which stands in the middle where there is room.
    expect(host.prop('user-code', 'align')).toBe('start')
    await host.env(DESK)
    expect(host.prop('user-code', 'align')).toBe('center')
    await host.press('open-browser')
    await host.tick(50)
    expect([host.clipboard, host.opened]).toEqual([['ABCD-1234'], ['https://cloud.example/device']])
    expect(read(host, 'code')[0]).toBe('Waiting for you there')
    // Another code is another wait: it was copied nowhere yet.
    const wait = w.status.connection as Json
    w.status = connection({ ...wait, device: { ...(wait.device as Json), user_code: 'WXYZ-9876' } })
    await host.press('another-code')
    await host.tick(200)
    expect(read(host, 'code')[0]).toBe('Type this at iii cloud')
    expect(called(host, 'iii-cloud::connect')).toHaveLength(2)
    w.status = status()
    await host.emitObserved('iii-cloud::on-change', { kind: 'connection' })
    await host.tick(1000)
    expect(read(host, 'headline')[0]).toBe('2 need you')
  })
  it('is the same on every page', async () => {
    for (const page of ['day', 'versions']) {
      await open(worker(world(), { status: out }), {}, page)
      expect(tagged(host, 'signed-out')).toHaveLength(1)
      if (page === 'day') host.dispose()
    }
  })
  it('says that one environment’s key opens only that one', async () => {
    await open(worker(world(), { status: connection({ method: 'api_key' }) }))
    expect(read(host, 'one-key')[0]).toBe('Signed in with one environment’s key')
    expect(paths(host)).toEqual([])
  })
  it('says it when the worker isn’t there', async () => {
    const w = worker(world(), { without: new Set(['iii-cloud::status']) })
    await open(w)
    // It may only be starting again: it is asked once more first.
    await host.tick(3000)
    expect(read(host, 'error')).toEqual([
      'Couldn’t read iii cloud',
      'The iii-cloud worker here is too old for it.',
      'Try again',
    ])
  })
})

describe('little of it', () => {
  it('says when there is no project', async () => {
    const w = worker(world())
    w.cloud.projects = []
    for (const options of WIDTHS) {
      await open(w, options)
      expect(read(host, 'no-project')[0]).toBe('No project yet')
      if (options !== WIDTHS[2]) host.dispose()
    }
  })
  it('is whole with one project and one environment', async () => {
    for (const options of WIDTHS) {
      const w = worker(world())
      w.cloud.projects = [w.cloud.projects[3]]
      await open(w, options)
      expect(read(host, 'headline')).toEqual(['Nothing needs you', 'Everything that is live answers.'])
      expect(read(host).join(' ')).toContain('Acme · 1 project, 1 environment')
      if (options !== WIDTHS[2]) host.dispose()
    }
  })
  it('shows a project without an environment, and one never deployed', async () => {
    const w = worker(world())
    w.cloud.projects[3].envs = []
    w.cloud.deployments['shop-dev'] = []
    await open(w)
    expect(read(host, 'project:docs')).toEqual(['docs', 'No requests counted', 'It has no environment yet'])
    expect(read(host, 'env:shop-dev')).toEqual(['dev', 'Nothing live yet'])
  })
})

describe('a lot of it', () => {
  const thirty = () => worker(crowd())
  it('draws thirty projects, and reads the day in detail of twenty-four environments at most', async () => {
    for (const options of WIDTHS) {
      await open(thirty(), options)
      await host.tick(1000)
      expect(read(host, 'headline')[0]).toBe('2 need you')
      const days = new Set(paths(host).filter((p) => p.endsWith('/traffic')))
      expect(days.size).toBeLessThanOrEqual(24)
      // The one in trouble and the busiest production, whatever their names.
      for (const id of ['cour-prod', 'shop-prod', 'supp-prod'])
        expect(days).toContain(`/teams/team-acme/environments/${id}/traffic`)
      if (options !== WIDTHS[2]) host.dispose()
    }
  })
  it('draws a row once: a new reading changes only what is in it', async () => {
    const w = thirty()
    await open(w, { env: DESK })
    await host.tick(1000)
    const drawn = () =>
      ['shop-stg', 'cour-prod', 'p05-staging'].map((id) => (host.find(`line:${id}`) as { id?: number }).id)
    const before = drawn()
    expect(before.every((id) => id !== undefined)).toBe(true)
    w.cloud.projects[2].envs[1].health = 'down'
    await host.tick(6 * MINUTE)
    expect(read(host, 'line:shop-stg')).toContain('It doesn’t answer')
    expect(drawn()).toEqual(before)
  })
  it('reads them again without holding the page', async () => {
    const w = thirty()
    await open(w, { env: DESK })
    await host.tick(1000)
    // What is drawn is there: from here on only what changed is looked at.
    ;(host as unknown as { stepBudgetMs: number }).stepBudgetMs =
      100 * (Number(process.env.III_NATIVE_UI_BUDGET_SCALE) || 1)
    w.cloud.projects[2].envs[1].health = 'down'
    await host.tick(31_000)
    expect(host.failed).toBeNull()
    expect(read(host, 'line:shop-stg')).toContain('It doesn’t answer')
  })
  it('draws what comes together one after the other, each in a step of its own', async () => {
    const w = thirty()
    await open(w, { env: DESK })
    await host.tick(1000)
    w.cloud.projects[2].envs[1].health = 'down'
    const { toVm, transcript } = host as unknown as { toVm: string[]; transcript: { dir: string; message: string }[] }
    const [from, asked] = [transcript.length, toVm.length]
    await host.tick(30_500)
    // Its health, its versions and its day come in one message.
    const together = toVm.slice(asked).find((m) => m.includes('checked_at') && m.includes('"deployments"')) ?? ''
    const after = transcript.slice(from).map((x) => (x.message === together ? 'asked' : x.dir))
    // One of the three changes nothing that is drawn.
    expect(after.slice(after.indexOf('asked') + 1).filter((x) => x === 'fromVm')).toHaveLength(2)
  })
  it('asks little while it stays open', async () => {
    await open(thirty())
    await host.tick(MINUTE)
    const before = paths(host).length
    await host.tick(10 * MINUTE)
    // The board twice a minute, the troubled every minute, two dozen days every five: about ten a minute.
    expect((paths(host).length - before) / 10).toBeLessThan(15)
  })
})

describe('names too long', () => {
  const LONG = 'a-very-long-name-that-somebody-gave-to-a-project-in-a-hurry-1'
  it('keeps them on one line that gives way, on every width', async () => {
    for (const options of WIDTHS) {
      const w = worker(world())
      w.cloud.projects[0].name = LONG
      w.cloud.projects[0].envs[0].name = LONG.slice(0, 40)
      await open(w, options)
      const texts: Json[] = []
      const walk = (n: ReturnType<TestHost['tree']>) => {
        if (n?.type === 'Text' && String(n.props?.text ?? '') === LONG) texts.push(n.props as Json)
        for (const c of Object.values(n?.slots ?? {})) for (const x of c) walk(x)
      }
      walk(host.tree())
      for (const t of texts) expect(t.maxLines).toBe(1)
      expect(read(host, 'headline')[0]).toBe('2 need you')
      if (options !== WIDTHS[2]) host.dispose()
    }
  })
})

describe('nothing about what is paid', () => {
  it('is on no page, whatever iii cloud answers', async () => {
    const w = worker(world())
    w.cloud.refused['/projects/summary'] = {
      status: 402,
      code: 'X',
      message: 'The reason nobody should read here',
    }
    await open(w)
    expect(read(host, 'error')).toEqual(['Couldn’t read your projects', 'Ask an owner of the team.', 'Try again'])
  })
  it('isn’t in the bundle’s own words', async () => {
    await open(worker(world()))
    const { readFileSync } = await import('node:fs')
    const { inject } = await import('vitest')
    const bundle = inject('bundle') as unknown
    const source =
      typeof bundle === 'string' && bundle.length > 1000
        ? bundle
        : readFileSync(String((bundle as { path?: string }).path ?? bundle), 'utf8')
    // Sentences of ours: what stands between quotes, has a space and a capital.
    const said = [...source.matchAll(/"([A-Z][^"\\]{3,160} [^"\\]*)"/g)].map((m) => m[1])
    expect(said.length).toBeGreaterThan(40)
    for (const s of said) {
      expect(s).not.toMatch(/\b(price|billing|invoice|trial|upgrade|subscription|payment)\b/i)
      expect(s).not.toContain('—')
    }
  })
})

describe('a refusal', () => {
  it('of the sign-in is said', async () => {
    const w = worker(world(), { status: out })
    w.more['iii-cloud::connect'] = () => {
      throw new HostError('CLOUD_UNREACHABLE', 'x')
    }
    await open(w)
    await host.press('sign-in')
    expect(host.toasts.map((t) => t.text)).toEqual(['Couldn’t sign in: iii cloud can’t be reached'])
  })
})
