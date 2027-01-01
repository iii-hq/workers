/** The way in: a code, a repository, what it needs, and one hold. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Begun, begun, ENV, file, giveBegin, HEAD, put, REPOS, repo, sendFirst } from './begin'
import { app, called, DESK, FOLD, PHONE, hold as press, read, tagged, throughEvery, type Worker, worker } from './fake'
import { MARK } from './up'
import { type Json, NOW, status, TEAM, world } from './world'

let host: TestHost
let w: Worker
let b: Begun
afterEach(() => host?.dispose())

const role = (as: string, more: Json[] = []): Json =>
  status({ connection: { ...(status().connection as Json), teams: [{ ...TEAM, role: as }, ...more] } })
const setup = (more: Partial<Begun> = {}, edit: (w: Worker) => void = () => {}) => {
  b = begun(more)
  w = giveBegin(worker(world()), b)
  if (more.role) w.status = role(more.role)
  edit(w)
}
const open = async (page = 'new', params: Json = {}, options = {}) => {
  host = await app(w, options)
  await host.mount(page, params as never)
  await host.tick(300)
}
/** The rows the marks of its workers stand in. */
const marks = () => {
  const out: ReturnType<TestHost['find']>[] = []
  const walk = (n: ReturnType<TestHost['find']>) => {
    const kids = Object.values(n.slots ?? {}).flat()
    if (kids.some((k) => String(k.props?.testTag).startsWith('stem:'))) out.push(n)
    for (const k of kids) walk(k)
  }
  walk(host.find('picture'))
  return out
}
const has = (tag: string) => host.findAll(tag).length > 0
const text = (tag: string) => read(host, tag).join(' ')
/** The words of a sentence, the ones that can be chosen in brackets. */
const said = () =>
  (host.find('sentence').props?.parts as (string | { text: string })[])
    .map((p) => (typeof p === 'string' ? p : `[${p.text}]`))
    .join(' ')
const hold = async (tag: string) => {
  await press(host, tag)
  await host.tick(300)
}
const writes = () => w.cloud.writes.map((x) => ({ path: x.path, body: x.body }))
const WIDTHS: [string, object][] = [
  ['a phone', {}],
  ['a fold', { env: FOLD }],
  ['a desk', { env: DESK }],
]

describe('a new project', () => {
  it.each(
    WIDTHS,
  )('starts with the newest repository that can go online, written as a sentence, on %s', async (_, o) => {
    setup()
    await open('new', {}, o)
    expect(said()).toBe('Put [acme/loyalty] online from main as [production]')
    expect(tagged(host, 'stem:')).toHaveLength(5)
    // Which stand side by side is said, never left to a row that breaks where a dot is missing.
    const rows = marks()
    expect(rows.map((r) => r.props?.wrap ?? false)).toEqual(rows.map(() => false))
    expect(rows.flatMap((r) => Object.values(r.slots ?? {}).flat())).toHaveLength(5)
    expect(text('make-then')).toBe('Nothing runs yet. From here on, a push to main goes online.')
    expect(writes()).toEqual([])
  })

  it('makes it, gives what it waits for in its place, and one hold puts it online', async () => {
    setup()
    await open()
    await host.press('make')
    await host.tick(500)
    expect(writes()).toEqual([
      {
        path: `/teams/${TEAM.id}/projects`,
        body: {
          repository_id: REPOS[0].id,
          manifest: 'worker-compose.yaml',
          environment_name: 'production',
          production: true,
        },
      },
    ])
    // Made: what was chosen can't be chosen again.
    expect(said()).toBe('Put acme/loyalty online from main as production')
    expect(read(host, 'to-go')).toEqual(['2 values to go'])
    expect(text('store:database main')).toContain('made for database')
    expect(has('put-online')).toBe(false)

    await hold('make:LOYALTY_SIGNING_KEY')
    expect(called(host, 'iii-cloud::secret::generate')).toEqual([{ environment_id: ENV, name: 'LOYALTY_SIGNING_KEY' }])
    expect(read(host, 'to-go')).toEqual(['1 value to go'])

    await host.press('type:RESEND_API_KEY')
    // The press asked for the field: what is typed next goes in it.
    expect(host.prop('field:RESEND_API_KEY', 'autofocus')).toBe(true)
    await host.type('field:RESEND_API_KEY', 're_made-up')
    await hold('set:RESEND_API_KEY')
    expect(has('to-go')).toBe(false)
    expect(text('first-makes')).toContain('the database main')
    expect(text('put-online')).toBe('Hold to put it online')

    await hold('put-online')
    expect(writes().at(-1)).toEqual({
      path: `/teams/${TEAM.id}/environments/${ENV}/deployments`,
      // With the plan that was on the screen, and the yes to what it makes.
      body: { commit: HEAD, confirm_resources: true, if_match: MARK },
    })
    expect(text('first-then')).toBe('You can leave. It goes on without this screen.')
    expect(JSON.stringify(host.toasts)).not.toContain('re_made-up')
  })

  it('keeps what was typed whatever the page is turned into', async () => {
    setup()
    await open('new', {}, { env: PHONE })
    await host.press('make')
    await host.tick(500)
    await host.press('type:RESEND_API_KEY')
    await host.type('field:RESEND_API_KEY', 're_made-up')
    const first = host.find('field:RESEND_API_KEY').id
    await throughEvery(host, () => [said(), host.prop('field:RESEND_API_KEY', 'value'), read(host, 'to-go')])
    // Another field, where it is drawn again, brings no keyboard back.
    const { id, props } = host.find('field:RESEND_API_KEY')
    expect(id === first || !props?.autofocus).toBe(true)
  })

  it('fills as its workers say hello, and says its address once it is online', async () => {
    setup({ given: new Set(['LOYALTY_SIGNING_KEY', 'RESEND_API_KEY']) })
    await open()
    await host.press('make')
    await host.tick(500)
    await hold('put-online')
    b.up.add('http')
    const d = w.cloud.deployments[ENV][0]
    for (const s of d.stages as Json[]) if (s.name === 'resources') s.status = 'passed'
    await host.tick(40_000)
    expect(text('store:database main')).toContain('It is there')
    expect(host.find('picture').props?.a11yLabel).toContain('1 of 5 started')
    Object.assign(d, { status: 'ready', current: true, finished_at: new Date(NOW).toISOString() })
    await host.tick(130_000)
    expect(read(host, 'online')).toEqual(['loyalty is online'])
    expect(text('address')).toContain('loyalty-production.acme.example')
    await host.press('see-project')
    await host.tick(200)
    expect(host.deck.at(-1)?.name).toBe('env')
  })

  it('takes another repository, and says what stands in the way of one that isn’t ready', async () => {
    setup()
    await open()
    await host.select('sentence', 'repo')
    expect(tagged(host, 'repo:')).toHaveLength(7)
    await host.press('repo:acme/warehouse-api')
    expect(said()).toBe('Put [acme/warehouse-api] online')
    expect(text('not-ready')).toContain('warehouse-api is a plain Fastify server in api/')
    expect(has('make')).toBe(false)
    await host.press('prepare')
    expect(JSON.stringify(host.chats)).toContain('Prepare acme/warehouse-api for iii cloud')

    await host.select('sentence', 'repo')
    await host.press('repo:acme/brand')
    expect(text('not-ready')).toContain('Nothing in it runs')
    expect(has('prepare')).toBe(false)

    await host.select('sentence', 'repo')
    await host.press('repo:acme/shop')
    expect(text('not-ready')).toContain('It has production, staging and dev.')
    await host.press('see-here')
    await host.tick(200)
    expect(host.deck.at(-1)?.name).toBe('env')
  })

  it('is started, not held, where it isn’t production', async () => {
    setup({ given: new Set(['LOYALTY_SIGNING_KEY', 'RESEND_API_KEY']) })
    await open()
    await host.select('sentence', 'env')
    await host.press('name:staging')
    expect(said()).toContain('as [staging]')
    expect(host.find('production').props?.checked).toBe(false)
    await host.press('make')
    await host.tick(500)
    expect(writes()[0].body).toMatchObject({ environment_name: 'staging', production: false })
    expect(text('put-online')).toBe('Put it online')
  })

  it('takes a name of the person’s own, only one iii cloud takes', async () => {
    setup()
    await open()
    await host.select('sentence', 'env')
    await host.press('name:other')
    expect(host.find('make').props?.enabled).toBe(false)
    await host.type('name', 'Live EU')
    expect(host.find('make').props?.enabled).toBe(false)
    await host.type('name', 'live-eu')
    await host.toggle('production')
    await host.press('make')
    await host.tick(500)
    expect(writes()[0].body).toMatchObject({ environment_name: 'live-eu', production: true })
  })

  it('asks which compose file where there are two', async () => {
    setup({
      repos: [
        repo('two', [file('api/worker-compose.yaml', ['api']), file('jobs/worker-compose.yaml', ['jobs', 'cron'])]),
      ],
    })
    await open()
    await host.select('sentence', 'file')
    await host.press('file:jobs/worker-compose.yaml')
    expect(said()).toContain('[jobs/worker-compose.yaml]')
    expect(tagged(host, 'stem:')).toHaveLength(2)
  })

  it('finds one among many by a part of its name', async () => {
    const many = Array.from({ length: 30 }, (_, i) => repo(`tool-${i}`, [file('worker-compose.yaml', ['api'])]))
    setup({ repos: [...many, ...REPOS] })
    await open()
    await host.select('sentence', 'repo')
    await host.tick(200)
    expect(tagged(host, 'repo:')).toHaveLength(37)
    await host.type('find-repo', 'loyal')
    expect(tagged(host, 'repo:')).toHaveLength(1)
    await host.type('find-repo', 'nothing like it')
    expect(text('none-found')).toContain('nothing like it')
  })

  it('says it when nobody gave iii cloud a repository, and looks again', async () => {
    setup({ repos: [] })
    await open()
    expect(text('no-repo')).toContain('once Acme gives iii cloud access to it on GitHub')
    b.repos = REPOS
    await host.press('look-again')
    await host.tick(300)
    expect(said()).toContain('[acme/loyalty]')
  })

  it('has no way in for who can’t make one, and says whom to ask', async () => {
    setup({ role: 'developer' })
    await open()
    expect(text('new-not-you')).toContain('Only an owner or an admin')
    expect(called(host, 'iii-cloud::api').some((p) => String(p.path).endsWith('/github/repositories'))).toBe(false)
    host.dispose()
    await open('root')
    expect(has('new-project')).toBe(false)
  })

  it('makes it once when the answer is lost, and says what became of it', async () => {
    setup({}, (x) => x.lost.add('iii-cloud::api::write'))
    await open()
    await host.press('make')
    await host.tick(500)
    expect(host.toasts.map((t) => t.text)).toEqual([
      'No answer about the project of acme/loyalty. It may have gone through.',
    ])
    // It was made: it says so by itself, and nothing offers to make it again.
    expect(text('not-ready')).toContain('loyalty is already here')
    expect(has('make')).toBe(false)
  })

  it('says a refusal without a word about money', async () => {
    setup({}, (x) => {
      x.cloud.refused['/projects'] = {
        status: 402,
        code: 'LIMIT_EXCEEDED',
        message: 'Upgrade the plan to add a project.',
      }
    })
    await open()
    await host.press('make')
    await host.tick(300)
    const all = JSON.stringify(host.toasts)
    expect(all).toContain('sk an owner of the team')
    expect(all).not.toMatch(/upgrade|plan/i)
  })
})

describe('an environment nothing was deployed to', () => {
  it.each(WIDTHS)('shows what it will be, what it waits for and the way online, on %s', async (_, o) => {
    setup({}, (x) => put(x.cloud))
    await open('env', { id: ENV }, o)
    expect(tagged(host, 'stem:')).toHaveLength(5)
    expect(read(host, 'to-go')).toEqual(['2 values to go'])
    expect(has('lack:RESEND_API_KEY')).toBe(true)
  })
  it('leads to what went wrong when its first version never got there', async () => {
    setup({}, (x) => {
      put(x.cloud)
      const d = sendFirst(x.cloud)
      Object.assign(d, { status: 'failed', finished_at: new Date(NOW).toISOString() })
    })
    await open('env', { id: ENV })
    expect(text('see-version')).toBe('See why #1 failed')
    await host.press('see-version')
    await host.tick(200)
    expect(host.deck.at(-1)?.name).toBe('deploy')
  })
  it('keeps its hold from whom production isn’t theirs, and says whom to ask', async () => {
    setup({ role: 'developer', given: new Set(['LOYALTY_SIGNING_KEY', 'RESEND_API_KEY']) }, (x) => put(x.cloud))
    await open('env', { id: ENV })
    expect(text('first-not-you')).toContain('Only an owner or an admin')
    expect(has('put-online')).toBe(false)
  })
  it('sends nothing when what it does changed meanwhile', async () => {
    setup({ given: new Set(['LOYALTY_SIGNING_KEY', 'RESEND_API_KEY']) }, (x) => {
      put(x.cloud)
      x.cloud.refused[`/${ENV}/deployments`] = { status: 409, code: 'CONFLICT', message: 'The plan changed.' }
    })
    await open('env', { id: ENV })
    await hold('put-online')
    expect(JSON.stringify(host.toasts)).toMatch(/Nothing was sent|Couldn’t send it/)
    expect(w.cloud.deployments[ENV]).toEqual([])
  })
  it('says it when its branch has no commit yet', async () => {
    setup({}, (x) => {
      put(x.cloud)
      x.cloud.commits[ENV] = []
    })
    await open('env', { id: ENV })
    expect(text('first-unread')).toBe('main has no commit yet.')
    expect(text('never')).toBe('Push to main, and its first version goes up here.')
    expect(has('put-online')).toBe(false)
  })
})

describe('no project yet', () => {
  it('is one thing to do', async () => {
    setup({}, (x) => {
      x.cloud.projects = []
    })
    await open('root')
    await host.press('new-project')
    await host.tick(300)
    expect(host.deck.at(-1)?.name).toBe('new')
    expect(said()).toContain('[acme/loyalty]')
  })
})
