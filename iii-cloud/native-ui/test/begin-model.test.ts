import { describe, expect, it } from 'vitest'
import { readSummary } from '../src/model/api'
import {
  choices,
  codeSize,
  envWrong,
  firstReady,
  frameOfFile,
  heard,
  LETTER_GAP,
  readRepos,
  repoLine,
  rowsOf,
  sentenceOf,
  standingOf,
  stemEdge,
  upNow,
} from '../src/model/begin'
import { readReview } from '../src/model/up'
import { begun, file, planOfNew, REPOS, repo } from './begin'
import { answer, type Json, TEAM, world } from './world'

const repos = (all: Json[] = REPOS) => readRepos({ repositories: all }, TEAM.id) ?? []
const [loyalty, warehouse, brand, shop] = repos()
const projects = (() => {
  const raw = (answer(world(), 'GET', `/teams/${TEAM.id}/projects/summary`) as { body: Json }).body
  return readSummary(raw, { id: TEAM.id, name: TEAM.name, role: TEAM.role })?.projects ?? []
})()
const not = (r: (typeof loyalty)[]) => {
  const s = standingOf(r[0], projects)
  if (s.kind !== 'not') throw new Error(`it is ${s.kind}`)
  return s
}

describe('which repositories there are', () => {
  it('says of each what it is, in one line', () => {
    expect(repos().map((r) => [r.name, repoLine(r, standingOf(r, projects))])).toEqual([
      ['acme/loyalty', 'worker-compose.yaml, 5 workers'],
      ['acme/warehouse-api', 'A Fastify server, no compose file yet'],
      ['acme/brand', 'Nothing here runs'],
      ['acme/shop', 'Already here'],
      ['acme/courier', 'Already here'],
      ['acme/support', 'Already here'],
      ['acme/docs', 'Already here'],
    ])
  })
  it('knows one that is here already however its name is written, and only in its own team', () => {
    const loud = repos([repo('SHOP', [])])
    expect(standingOf(loud[0], projects).kind).toBe('here')
    expect(standingOf({ ...shop, teamId: 'another' }, projects).kind).toBe('ready')
  })
  it('starts with the newest that can go online, never with one that can’t', () => {
    expect(firstReady(repos(), projects)?.name).toBe('acme/loyalty')
    expect(firstReady([warehouse, brand, shop], projects)).toBeNull()
  })
  it('says what stands in the way, and asks an agent only for what one can do', () => {
    expect(not([warehouse])).toMatchObject({
      title: 'It isn’t ready for iii cloud yet',
      text: 'warehouse-api is a plain Fastify server in api/. iii cloud runs workers, so its routes become functions first. An agent can do that and open a pull request.',
    })
    expect(not([warehouse]).ask).toContain('Prepare acme/warehouse-api for iii cloud. It is a Fastify server in api/')
    expect(not([brand])).toMatchObject({ title: 'Nothing in it runs', ask: null })
    const [python] = repos([repo('ml', [], { code: { path: '.', runtime: 'python', start: 'python main.py' } })])
    expect(not([python]).text).toBe(
      'ml has Python code, and no worker-compose.yaml that says how it runs. An agent can write one and open a pull request.',
    )
    // Nothing was read isn't nothing there.
    expect(not(repos([repo('new', [], { unreadable: true })]))).toMatchObject({
      title: 'Its files can’t be read',
      ask: null,
    })
  })
  it('says which line of a compose file is wrong, in iii’s own words and as plain text', () => {
    const bad = file('worker-compose.yaml', [], {
      choosable: true,
      invalid: { code: 'INVALID_COMPOSE_FILE', file: 'worker-compose.yaml', line: 14, message: 'unknown field `imge`' },
    })
    const [r] = repos([repo('typo', [bad])])
    expect(choices(r)).toEqual([])
    expect(not([r]).text).toBe('worker-compose.yaml: it can’t be read, line 14: unknown field imge.')
    const [plural] = repos([
      repo('plural', [file('workers-compose.yaml', [], { choosable: false, issue: 'PLURAL_FILENAME' })]),
    ])
    expect(not([plural]).text).toContain('its name has an s too many')
  })
})

describe('the sentence', () => {
  const text = (parts: ReturnType<typeof sentenceOf>) =>
    parts.map((p) => (typeof p === 'string' ? p : `[${p.text}]`)).join(' ')
  it('has a line under what is chosen, and none under the branch: iii cloud takes the repository’s own', () => {
    expect(text(sentenceOf(loyalty, loyalty.files[0], 'production'))).toBe(
      'Put [acme/loyalty] online from main as [production]',
    )
    expect(text(sentenceOf(loyalty, loyalty.files[0], 'production', true))).toBe(
      'Put acme/loyalty online from main as production',
    )
    expect(text(sentenceOf(null, null, 'production'))).toBe('Put [] online')
    expect(text(sentenceOf(brand, null, 'production'))).toBe('Put [acme/brand] online')
  })
  it('asks which compose file only where there is more than one that can be it', () => {
    const [two] = repos([
      repo('two', [
        file('api/worker-compose.yaml', ['api']),
        file('jobs/worker-compose.yaml', ['jobs']),
        file('workers-compose.yaml', [], { choosable: false, issue: 'PLURAL_FILENAME' }),
      ]),
    ])
    expect(text(sentenceOf(two, two.files[1], 'staging'))).toBe(
      'Put [acme/two] online from main , with [jobs/worker-compose.yaml] , as [staging]',
    )
    expect(repoLine(two, standingOf(two, projects))).toBe('2 compose files')
  })
  it('takes only a name iii cloud takes', () => {
    expect(['production', 'eu-west-2', 'a'].map(envWrong)).toEqual([null, null, null])
    for (const name of ['', 'Production', 'a_b', '-a', 'a-', 'a--b', 'x'.repeat(31)])
      expect(envWrong(name)).not.toBeNull()
  })
})

describe('what it is made of', () => {
  const b = begun()
  const review = (more = b) => {
    const r = readReview(planOfNew(more))
    if (!r) throw new Error('no review')
    return r
  }
  it('puts its own workers first, each on its machine, and says which waits for what', () => {
    const f = review().frame
    expect(f.houses.map((h) => [h.name, h.memory, h.stems.map((s) => s.name)])).toEqual([
      ['app', '1 GiB', ['points', 'rewards']],
      ['iii', '1 GiB', ['http', 'database', 'queue']],
    ])
    expect(f.houses[0].stems.map((s) => [s.own, s.waits])).toEqual([
      [true, ['LOYALTY_SIGNING_KEY']],
      [true, ['RESEND_API_KEY']],
    ])
    expect(f.houses[1].stems.every((s) => !s.own && !s.waits.length)).toBe(true)
    expect(f.stores.map((s) => [s.kind, s.name, s.by])).toEqual([
      ['Postgres', 'main', 'database'],
      ['Queue', 'earned', 'queue'],
    ])
    expect(heard(f, new Set())).toBe(
      '5 workers, points and rewards from the repository. Postgres main and Queue earned. points and rewards wait for a value',
    )
  })
  it('leaves out what it only connects to, and a worker no machine was named for still stands', () => {
    const plan = planOfNew(
      begun({
        plan: {
          groups: [],
          resources: [
            { kind: 'database', alias: 'old', mode: 'external', action: 'reuse', via: 'database', binding: null },
          ],
        },
      }),
    )
    const f = readReview(plan)?.frame
    expect(f?.stores).toEqual([])
    expect(f?.houses.map((h) => h.stems.length)).toEqual([5])
  })
  it('fills as it goes up: what is made by its stage, a worker when it says so itself', () => {
    const f = review().frame
    const d = (stages: Record<string, string>, status = 'in_progress') =>
      ({ status, stages: Object.entries(stages).map(([name, s]) => ({ name, status: s })) }) as never
    const says = (names: string[]) => ({ workers: names.map((worker) => ({ worker, ready: true })) }) as never
    expect([...upNow(f, null, null)]).toEqual([])
    expect([...upNow(f, d({ resources: 'running' }), says([]))]).toEqual([])
    expect([...upNow(f, d({ resources: 'passed' }), says(['http']))]).toEqual(['database main', 'queue earned', 'http'])
    expect(upNow(f, d({}, 'ready'), null).size).toBe(7)
  })
  it('knows only the names before anything is made', () => {
    const f = frameOfFile(loyalty.files[0])
    expect(f.houses[0].stems.map((s) => s.name)).toEqual(['points', 'rewards', 'http', 'database', 'queue'])
    expect(f.stores).toEqual([])
    for (const own of [true, false]) for (const r of stemEdge(own)) expect(r.h).toBeGreaterThan(0)
  })
})

it('sets the code in rows of the same length, without what stands between its letters', () => {
  expect(rowsOf('ABCD-1234', 4).map((r) => r.join(''))).toEqual(['ABCD', '1234'])
  expect(rowsOf('WXYZ 12', 4).map((r) => r.join(''))).toEqual(['WXYZ', '12'])
  expect(rowsOf('ABCD-1234', 8)).toHaveLength(1)
})
it('sets the code as large as its page takes: in one row where that is large enough, else four in a row', () => {
  expect(codeSize(8, 342)).toEqual({ across: 4, cell: 75, size: 113 })
  expect(codeSize(8, 560).across).toBe(4)
  expect(codeSize(8, 771)).toEqual({ across: 8, cell: 84, size: 120 })
  expect(codeSize(8, 940)).toEqual({ across: 8, cell: 100, size: 120 })
  // On its side a phone has room for one low row, and what is pressed under it.
  expect(codeSize(8, 796, 84)).toEqual({ across: 8, cell: 87, size: 84 })
  expect(codeSize(8, 280).size).toBeGreaterThan(80)
  // Whatever the page is, and however low, it is never wider than it.
  for (let wide = 280; wide <= 1000; wide += 1)
    for (const most of [84, 120]) {
      const { across, cell, size } = codeSize(8, wide, most)
      expect(across * cell + (across - 1) * LETTER_GAP).toBeLessThanOrEqual(wide)
      expect(size * 0.6).toBeLessThanOrEqual(cell)
    }
})
