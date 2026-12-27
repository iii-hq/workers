import { describe, expect, it } from 'vitest'
import {
  bodyOf,
  bringsOf,
  inFile,
  lettersOf,
  readDomains,
  readPlan,
  readSettings,
  recordsOf,
  type Settings,
  sentencesOf,
  typedHost,
  waitingText,
  wasText,
  worthOf,
  written,
  wrongWith,
} from '../src/model/settings'
import { environment } from './settings'

const of = (more = {}) => readSettings(environment(more)) as Settings
/** As it reads: the words that change between brackets. */
const says = (s: Settings) =>
  sentencesOf(s).map((parts) =>
    parts
      .map((p) => (typeof p === 'string' ? p : `[${p.text}]`))
      .join(' ')
      .replace(/ ([.,])/g, '$1'),
  )

describe('an environment in sentences', () => {
  it('says how it is deployed, checked, opened, and called', () => {
    expect(says(of())).toEqual([
      '[Every push] to [main] deploys [worker-compose.yaml], built with [pnpm build]. [api] runs [pnpm migrate] first. It is live when [/healthz] answers within [30 s].',
      '[Anyone] can open courier.acme.example. It is [on], and is called [production].',
    ])
  })
  it('says what isn’t set too, so that it can be', () => {
    const bare = of({ settings: {}, web_access: { access: 'team', console: true }, status: 'stopped' })
    expect(says(bare)).toEqual([
      '[Every push] to [main] deploys [worker-compose.yaml], built [as each worker says]. [Nothing] runs before it. [No address] is asked before it is live.',
      'Only the team can open courier.acme.example. It is [stopped], and is called [production].',
    ])
  })
  it('has nothing to start or stop while it is being removed', () => {
    expect(says(of({ status: 'deleting' }))[1]).toMatch(/It is being removed, and is called \[production\]\.$/)
  })
  it('says who deploys it when no push does', () => {
    expect(says(of({ deploy_trigger: 'ci' }))[0]).toMatch(/^\[Your own CI\] deploys \[worker-compose.yaml\], built/)
    expect(says(of({ deploy_trigger: 'prebuilt', branch: null }))[0]).toMatch(
      /^\[Your own CI\] builds and sends \[worker-compose.yaml\]\. \[api\]/,
    )
  })
  it('is nothing when it can’t be read', () => {
    for (const raw of [null, {}, { name: 'x' }, 'x']) expect(readSettings(raw)).toBe(null)
  })
})

describe('a change', () => {
  it('sends only its own setting, whole', () => {
    const s = of()
    expect(bodyOf(s, 'timeout', '15s')).toEqual({ settings: { healthcheck: { path: '/healthz', timeout: '15s' } } })
    expect(bodyOf(s, 'path', '/up')).toEqual({ settings: { healthcheck: { path: '/up', timeout: '30s' } } })
    expect(bodyOf(s, 'path', null)).toEqual({ settings: { healthcheck: null } })
    expect(bodyOf(s, 'release', 'x')).toEqual({ settings: { release: { worker: 'api', command: 'x', timeout: '5m' } } })
    expect(bodyOf(s, 'release', null)).toEqual({ settings: { release: null } })
    expect(bodyOf(s, 'worker', 'notify')).toEqual({
      settings: { release: { worker: 'notify', command: 'pnpm migrate', timeout: '5m' } },
    })
    expect(bodyOf(of({ settings: {} }), 'release', 'x', ['notify'])).toEqual({
      settings: { release: { worker: 'notify', command: 'x' } },
    })
    // What isn't sent of it is lost there: all of it goes back.
    expect(bodyOf(s, 'access', 'team')).toEqual({
      settings: { web: { serve: 'container', port: 3000, access: 'team' } },
    })
    expect(bodyOf(s, 'branch', 'live')).toEqual({ branch: 'live' })
    expect(bodyOf(s, 'trigger', 'ci')).toEqual({ deploy_trigger: 'ci' })
  })
  it('is written as iii cloud writes it', () => {
    expect(['15', '15 s', '2 min', '2m', ' 90 sec '].map((t) => written('timeout', t))).toEqual([
      '15s',
      '15s',
      '2m',
      '2m',
      '90s',
    ])
    expect(written('build', '  ')).toBe(null)
  })
  it('is refused here when iii cloud would refuse it', () => {
    const bad = (word: Parameters<typeof wrongWith>[0], ...all: (string | null)[]) =>
      all.map((v) => wrongWith(word, v) !== null)
    expect(bad('timeout', '15s', '2m', '0s', '1h', null)).toEqual([false, false, true, true, true])
    expect(bad('path', '/x', null, 'x', '/a b')).toEqual([false, false, true, true])
    expect(bad('branch', 'feat/x', 'feat/*', 'a b', null)).toEqual([false, true, true, true])
    expect(bad('name', 'staging-2', 'Staging', '-a', 'a'.repeat(31), null)).toEqual([false, true, true, true, true])
    expect(bad('build', 'a\nb', 'a', null)).toEqual([true, false, false])
  })
  it('says what waits for the next deploy, and what the compose file sets too', () => {
    const s = of({ pending: ['healthcheck', 'runtimes', 'something_new'], from_file: ['healthcheck'] })
    expect(waitingText(s)).toBe('3 changes, saved: when it is live, its runtimes and something new')
    expect([inFile(s, 'timeout'), inFile(s, 'build'), inFile(s, 'branch')]).toEqual([true, false, false])
    expect(worthOf(s, 'timeout')).toBe('30s')
    expect((['timeout', 'access', 'trigger', 'build'] as const).map((w) => wasText(s, w))).toEqual([
      'It was 30 s.',
      'It was anyone.',
      'It was every push.',
      'It was pnpm build.',
    ])
    expect(wasText(of({ settings: {} }), 'release')).toBe('There was none.')
  })
})

describe('an address', () => {
  const [one] = readDomains({
    domains: [
      {
        id: 'd1',
        hostname: 'go.acme.example',
        status: 'pending_dns',
        verification: { type: 'TXT', name: 'n', value: 'v' },
      },
      { id: 'd2', hostname: 'x', status: 'odd' },
    ],
  }) as never as [Parameters<typeof recordsOf>[0]]
  it('has the record that proves it, and the one that brings it here', () => {
    expect(recordsOf(one, 'courier.acme.example').map((r) => [r.type, r.name, r.value])).toEqual([
      ['TXT', 'n', 'v'],
      ['CNAME', 'go.acme.example', 'courier.acme.example'],
    ])
    expect(recordsOf(one, null).length).toBe(1)
    expect(lettersOf(one, null)).toBe(
      'Please add these records to the DNS of go.acme.example:\n\nTXT\nName: n\nValue: v',
    )
    expect(readDomains({})).toBe(null)
  })
  it('is taken as it was pasted', () => {
    expect(typedHost(' https://Go.acme.example/x ')).toBe('go.acme.example')
    for (const t of ['', 'acme', 'a b.example', '-x.example', '*.acme.example']) expect(typedHost(t)).toBe(null)
  })
})

describe('what a version that waits brings', () => {
  const plan = readPlan({
    plan: {
      settings: { release: { worker: 'inbox', command: 'pnpm migrate' } },
      changes: {
        baseline: true,
        workers: { added: ['voice'], removed: ['old'], changed: [{ name: 'inbox', fields: ['code'] }, { fields: [] }] },
        resources: { added: ['storage/voice'], removed: [], changed: [] },
      },
    },
  })
  it('is said in the order it happens', () => {
    expect(bringsOf(plan, 87, 'x.example')).toEqual([
      { title: 'The bucket voice is made', detail: 'It is there from then on.' },
      { title: 'pnpm migrate runs first', detail: 'inbox runs it. If it fails, #87 goes on.' },
      { title: 'voice is new, inbox changes, old goes away' },
      { title: 'It serves x.example', detail: '#87 does until then, and is kept.' },
    ])
  })
  it('is only the end when nothing else is known, or nothing serves', () => {
    expect(bringsOf(null, null, null)).toEqual([{ title: 'It serves', detail: 'Nothing does so far.' }])
    expect(readPlan({ plan: { settings: {}, changes: { baseline: false, workers: { added: ['a'] } } } })?.workers).toBe(
      null,
    )
    expect(readPlan({})).toBe(null)
  })
})
