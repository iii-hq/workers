/** The versions of an environment: the list, one on its way, one that failed, and going back. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, paths, hold as press, read, tagged, type Worker, worker } from './fake'
import { at, deployment, type Json, MINUTE, NOW, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const ROOMS = { phone: {}, fold: FOLD, desk: DESK }
async function open(page: string, params: Json, w: Worker = worker(world()), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount(page, params as never)
  await host.tick(300)
  return w
}
const deploys = (id: string, w?: Worker, options?: Parameters<typeof app>[1]) =>
  open('env', { id, tab: 'deploys' }, w, options)
const version = (env: string, n: number, w?: Worker, options?: Parameters<typeof app>[1]) =>
  open('deploy', { env, id: `dep-${env}-${n}` }, w, options)
const there = (tag: string) => tagged(host, tag).length > 0
const hold = (tag: string, ms?: number) => press(host, tag, ms)
const said = () => host.toasts.map((t) => t.text)
const writes = (w: Worker) =>
  w.cloud.writes.map((x) => `${x.method} ${x.path.replace('/teams/team-acme/environments/', '')}`)
const drop = (w: Worker, env: string, n: number) => {
  w.cloud.deployments[env] = w.cloud.deployments[env].filter((d) => d.number !== n)
}

/** The marks over a chart, from the left of the screen to its right: a host that lays out from right to left turns its rows. */
function marks(tag: string, turned: boolean): (string | number)[] {
  const out: (string | number)[] = []
  const walk = (node: ReturnType<TestHost['find']>) => {
    if (node.props?.role === 'codeSmall' && typeof node.props.text === 'string' && /\d/.test(node.props.text))
      out.push(node.props.text)
    const kids = Object.values(node.slots ?? {}).flat() as ReturnType<TestHost['find']>[]
    for (const kid of node.type === 'Row' && turned ? [...kids].reverse() : kids) walk(kid)
  }
  walk(host.find(tag))
  return out
}

describe('where a language is read from right to left', () => {
  it('has every version over its own bar: time runs to the right in a chart', async () => {
    await deploys('shop-prod')
    const usual = marks('turns', false)
    expect(usual.length).toBeGreaterThan(5)
    expect([...usual].map(Number).sort((a, b) => a - b)).toEqual(usual.map(Number))
    host.dispose()
    await deploys('shop-prod', undefined, { env: { platform: 'android', locale: 'ar-EG' } })
    expect(marks('turns', true)).toEqual(usual)
    host.dispose()
    // The other apps are in English only: their rows stay as they are.
    await deploys('shop-prod', undefined, { env: { platform: 'ios', locale: 'ar-EG' } })
    expect(marks('turns', false)).toEqual(usual)
  })
})

describe('for who hears it', () => {
  /** What the bars of a chart say, and in what color: a color that means something is a word there. */
  const bars = (tag: string) => {
    const [labels, tones] = [host.prop(tag, 'labels'), host.prop(tag, 'tones')] as [string[], string[]]
    const values = host.prop(tag, 'series') as (number | null)[]
    return labels.map((l, i) => [l, values[i], tones[i]]).filter(([l]) => l)
  }
  it('has a version that failed said once, and not as “danger”', async () => {
    await deploys('shop-prod')
    const failed = bars('took').filter(([l]) => /didn’t go live/.test(String(l)))
    expect(failed.length).toBeGreaterThan(0)
    // Its body is a picture then, so the chart has no value to put a word on.
    expect(failed.every(([, v]) => v === null)).toBe(true)
    expect(
      bars('took')
        .filter(([, v]) => v !== null)
        .map(([, , tone]) => tone),
    ).not.toContain('danger')
  })
  it('has a version and what it does once, over a day', async () => {
    await open('env', { id: 'cour-prod' })
    const said = tagged(host, 'mark:').map((n) => [n, host.prop(`mark:${n}`, 'a11yLabel')])
    expect(said).toContainEqual(['57', '#57 serves'])
    for (const [n, words] of said) expect(words).toMatch(new RegExp(`^#${n} [a-z]`))
  })
})

describe('the list', () => {
  it('is a tab of the environment, and opens on what serves', async () => {
    await open('env', { id: 'shop-prod' })
    expect(there('deploys-title')).toBe(false)
    await host.select('tabs', 1)
    await host.tick(200)
    expect(read(host, 'deploys-title')).toEqual(['#212 live for 22 hours'])
    expect(read(host, 'rhythm')).toEqual([
      '3 of 12 versions failed in 30 days, another live in 4 h 19 min. Usually live in 4:06.',
    ])
    expect(tagged(host, 'version:')).toEqual(['212'])
    const detail = read(host, 'version:212')
    for (const text of ['Split the address form', '51ad9c0', '3:56', 'to go live', 'CHANGED SINCE #208'])
      expect(detail).toContain(text)
  })
  it('goes to the log of the environment, and to the one of a version from its first word', async () => {
    await deploys('shop-prod')
    expect((host.prop('tabs', 'options') as string[]).slice(0, 3)).toEqual(['Now', 'Deploys', 'Logs'])
    await host.select('tabs', 2)
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'logs', params: { id: 'shop-prod' } })
    host.dispose()
    await version('shop-prod', 209)
    await host.press('all-log')
    expect(host.deck[host.deck.length - 1]).toMatchObject({
      name: 'logs',
      params: { id: 'shop-prod', deployment: 'dep-shop-prod-209' },
    })
  })
  it('says why another failed and what went live after it, a tap away', async () => {
    await deploys('shop-prod')
    await host.press('turn:209')
    await host.tick(100)
    expect(read(host, 'failure')).toEqual(['It stopped while building. #212 went live 5 h 20 min later.'])
    await host.press('see-why')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'deploy' })
  })
  it('goes further back a page at a time, and is only the newest twelve on a phone', async () => {
    await deploys('shop-prod')
    expect(tagged(host, 'turn:')).toHaveLength(12)
    expect(there('turn:178')).toBe(false)
    await host.press('older')
    expect(tagged(host, 'turn:')).toEqual(['178'])
    await host.press('newer')
    expect(tagged(host, 'turn:')).toHaveLength(12)
  })
  it('draws the newest of the weeks first and the others after, and none again', async () => {
    host = await app(worker(world()), { env: DESK })
    await host.mount('env', { id: 'shop-prod', tab: 'deploys' } as never)
    const nodes = () => {
      const out = new Map<string, unknown>()
      const walk = (n: ReturnType<TestHost['tree']>) => {
        const text = String(n?.props?.text ?? '')
        if (n?.type === 'Text' && n.props?.role === 'codeSmall' && /^\d{3}$/.test(text))
          out.set(text, (n as { id?: number }).id)
        for (const c of Object.values(n?.slots ?? {})) for (const x of c) walk(x)
      }
      if (there('weeks')) walk(host.find('weeks') as never)
      return out
    }
    await host.tick(300)
    // How many of them each answer of the app brings: its week has more than come in one.
    const each = (host.messages as string[]).map((m) => (m.match(/^|,"(1\d\d|20\d|21[0-4])"\]/g) ?? []).length - 1)
    expect(Math.max(...each)).toBeLessThanOrEqual(8)
    expect(each.reduce((a, b) => a + b, 0)).toBeGreaterThan(8)
    const before = nodes()
    expect(before.has('214')).toBe(true)
    await host.tick(6 * MINUTE)
    expect(nodes()).toEqual(before)
  })
  it('shows four weeks on a desk, each version once, and one person’s alone', async () => {
    await deploys('shop-prod', undefined, { env: DESK })
    expect(tagged(host, 'week')).toHaveLength(4 * 2 + 1)
    const drawn = () => read(host, 'weeks').filter((t) => /^\d{3}$/.test(t))
    expect(drawn().filter((n) => n === '214')).toHaveLength(1)
    await host.press('by:Mira')
    await host.tick(50)
    expect(drawn()).toEqual(['183', '197'])
    await host.press('by:Mira')
    expect(drawn()).toContain('214')
  })
  it('leads to what waits before production, and how many they are', async () => {
    const w = worker(world())
    drop(w, 'shop-prod', 214)
    await deploys('shop-prod', w)
    expect(host.prop('bring', 'text')).toBe('Bring 5 commits from staging')
    await host.press('bring')
    expect(host.deck.map((x) => [x.name, x.params]).pop()).toEqual([
      'up',
      { project: 'shop', from: 'shop-stg', to: 'shop-prod' },
    ])
    expect(writes(w)).toEqual([])
  })
  it('offers the way back from what goes wrong, before anything else', async () => {
    const w = await deploys('cour-prod')
    expect(tagged(host, 'version:')).toEqual(['57'])
    expect(host.prop('go-back', 'text')).toBe('Go back to #56')
    expect(host.prop('go-back', 'kind')).toBe('primary')
    await host.press('go-back')
    await host.tick(300)
    expect(read(host, 'back-title')).toEqual(['Back to #56'])
    expect(writes(w)).toEqual([])
  })
  it('has no foot when nothing can be done, and still opens how it went up', async () => {
    // #214 is on its way: nothing can come back under it.
    await deploys('shop-prod')
    expect(there('next')).toBe(false)
    expect(host.prop('see-how', 'text')).toBe('How #212 went up')
    await host.press('see-how')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'deploy', params: { id: 'dep-shop-prod-212' } })
  })
  it('never went live: says how the first one comes, in every room', async () => {
    for (const env of Object.values(ROOMS)) {
      const w = worker(world())
      w.cloud.deployments['shop-dev'] = []
      await deploys('shop-dev', w, { env })
      expect(read(host, 'no-versions')).toEqual(['Push to dev, and its first version goes up here.'])
      expect(there('turns') || there('weeks') || there('next')).toBe(false)
      if (env !== DESK) host.dispose()
    }
  })
  it('has one version only: no line for the usual, nothing to compare, no way back', async () => {
    const w = worker(world())
    w.cloud.deployments['docs-prod'] = w.cloud.deployments['docs-prod'].slice(0, 1)
    await deploys('docs-prod', w)
    expect(tagged(host, 'turn:')).toEqual(['31'])
    expect(there('changes') || there('go-back') || there('next')).toBe(false)
  })
  it('keeps what it had when iii cloud goes away, and says so', async () => {
    const w = await deploys('cour-prod')
    w.cloud.refused['/deployments'] = { status: 503, code: 'DOWN', message: 'x' }
    await host.tick(6 * MINUTE)
    expect(read(host, 'deploys-old')).toEqual([
      'Couldn’t read the versions: iii cloud has a problem of its own. These are from before',
    ])
    expect(there('turn:57')).toBe(true)
  })
  it('says it can’t be read, when it never could', async () => {
    const w = worker(world())
    w.cloud.refused['/deployments'] = { status: 503, code: 'DOWN', message: 'x' }
    await deploys('cour-prod', w)
    expect(read(host, 'deploys-old')).toEqual(['Couldn’t read the versions: iii cloud has a problem of its own'])
    expect(there('no-versions')).toBe(false)
    // The project says what serves; that nothing ever did would be made up.
    expect(read(host, 'deploys-title')[0]).toMatch(/^#57 live for /)
    expect(read(host, 'known')).toEqual(['#57, Keep the route history in memory', 'Serves since'])
  })
  it('reads it again when it is asked to, and goes on from there', async () => {
    const w = worker(world())
    w.cloud.refused['/deployments'] = { status: 503, code: 'DOWN', message: 'x' }
    await deploys('supp-prod', w)
    // What is on its way or waits is told too.
    expect(tagged(host, 'known:')).toEqual(['88', '87'])
    delete w.cloud.refused['/deployments']
    await host.press('read-again')
    await host.tick(100)
    expect([there('turn:87'), there('known'), there('deploys-old')]).toEqual([true, false, false])
  })
  it('doesn’t say that nothing went live when nobody knows', async () => {
    const w = worker(world())
    w.cloud.deployments['shop-dev'] = []
    w.cloud.refused['/deployments'] = { status: 503, code: 'DOWN', message: 'x' }
    await deploys('shop-dev', w)
    expect(read(host, 'deploys-title')).toEqual(['Its versions can’t be read now'])
  })
  it('reads nothing of two versions where the worker can’t compare them', async () => {
    const w = worker(world(), { without: new Set(['iii-cloud::version::changes', 'iii-cloud::version::file']) })
    await deploys('cour-prod', w)
    expect(there('changes')).toBe(false)
    expect(called(host, 'iii-cloud::version::changes')).toEqual([])
  })
})

describe('one on its way', () => {
  it('stands beside what serves, stage by stage, in every room', async () => {
    for (const env of Object.values(ROOMS)) {
      await version('shop-prod', 214, undefined, { env })
      expect(read(host, 'going')[0]).toBe('#214 is going live')
      expect(read(host, 'usual')).toEqual(['usually 4:06'])
      expect(tagged(host, 'step:')).toEqual([
        'routes_tls',
        'workers',
        'config_secrets',
        'resources',
        'build',
        'validation',
      ])
      expect(read(host, 'step:workers')).toContain('3 of 5, api')
      expect(read(host, 'step:build')).toContain('1:46')
      expect(read(host, 'until')).toEqual(['It is starting the workers. #212 serves until it is ready.'])
      expect(read(host, 'words').join(' ')).toContain('reading the stock takes longer than usual')
      if (env !== DESK) host.dispose()
    }
  })
  it('is stopped only when held, and only the one on the screen', async () => {
    const w = await version('shop-prod', 214)
    await host.press('cancel:dep-shop-prod-214')
    expect(writes(w)).toEqual([])
    await hold('cancel:dep-shop-prod-214')
    expect(writes(w)).toEqual(['POST shop-prod/deployments/dep-shop-prod-214/cancel'])
    expect(said().slice(-1)).toEqual(['#214 was canceled'])
    await host.tick(500)
    expect(read(host, 'version-title')).toEqual(['#214 never went live'])
    expect(read(host, 'never-live')).toEqual(['It was canceled at Workers. Nothing changed for its visitors.'])
    expect(read(host, 'v-took')).not.toContain('to go live')
  })
  it('isn’t stopped when it went live meanwhile, and says so', async () => {
    const w = await version('shop-prod', 214)
    const d = w.cloud.deployments['shop-prod'].find((x) => x.number === 214) as Json
    for (const x of w.cloud.deployments['shop-prod']) x.current = false
    Object.assign(d, { status: 'ready', current: true, finished_at: new Date(NOW).toISOString() })
    await hold('cancel:dep-shop-prod-214')
    expect([writes(w), said().slice(-1)]).toEqual([[], ['#214 is live already. Nothing was sent.']])
    await host.tick(500)
    expect(read(host, 'version-title')).toEqual(['#214 is live'])
  })
  it('can’t be stopped once its address moves: no button, and why', async () => {
    const w = worker(world())
    drop(w, 'shop-prod', 214)
    w.cloud.deployments['shop-prod'].push(
      deployment({
        n: 214,
        env: 'shop-prod',
        asked: NOW - MINUTE,
        by: 'Ana',
        sha: 'x',
        message: 'M',
        status: 'in_progress',
        stage: 5,
      }),
    )
    await version('shop-prod', 214, w)
    expect(there('cancel:')).toBe(false)
    expect(read(host, 'too-late')).toEqual(['Its address is moving over: it can’t be stopped any more'])
  })
  it('says once that nobody answered, and never sends it twice by itself', async () => {
    const w = worker(world(), { lost: new Set(['iii-cloud::api::write']) })
    await version('shop-prod', 214, w)
    await hold('cancel:dep-shop-prod-214')
    expect(said().slice(-1)).toEqual(['No answer about canceling #214. It may have gone through.'])
    await host.tick(5000)
    expect(called(host, 'iii-cloud::api::write')).toHaveLength(1)
  })
  it('follows it by one stream, reads at once what it says, and lets go when it is over', async () => {
    const w = await version('shop-prod', 214)
    const follows = called(host, 'iii-cloud::stream::follow')
    expect(follows).toMatchObject([{ kind: 'deployment', deployment_id: 'dep-shop-prod-214' }])
    const before = paths(host).filter((p) => p.endsWith('/deployments/dep-shop-prod-214')).length
    for (let i = 0; i < 40; i++)
      await host.emitObserved('iii-cloud::on-stream', {
        follow_id: String(follows[0].follow_id),
        type: 'event',
        event: { log: i },
      })
    await host.tick(1200)
    const after = paths(host).filter((p) => p.endsWith('/deployments/dep-shop-prod-214')).length
    expect(after - before).toBe(1)
    const d = w.cloud.deployments['shop-prod'].find((x) => x.number === 214) as Json
    Object.assign(d, { status: 'canceled', finished_at: new Date(NOW).toISOString() })
    await host.tick(MINUTE)
    expect(called(host, 'iii-cloud::stream::unfollow')).toHaveLength(1)
  })
  it('is read seldom once it is over', async () => {
    await version('shop-prod', 212)
    const count = () => paths(host).filter((p) => /dep-shop-prod-212$|\/logs$/.test(p)).length
    const before = count()
    await host.tick(4 * MINUTE)
    expect(count() - before).toBeLessThanOrEqual(1)
  })
  it('waits its turn, and says for whom', async () => {
    const w = worker(world())
    w.cloud.deployments['shop-prod'].push(
      deployment({
        n: 215,
        env: 'shop-prod',
        asked: NOW - MINUTE,
        by: 'Leo',
        sha: 'y',
        message: 'Next',
        status: 'queued',
        more: { status_detail: 'waiting for #214' },
      }),
    )
    await version('shop-prod', 215, w)
    expect(read(host, 'going')[0]).toBe('#215 waits its turn')
    expect(read(host, 'until')).toEqual(['It is waiting for #214. #212 serves until it is ready.'])
  })
  it('that waits for a value takes it here', async () => {
    await version('supp-prod', 88)
    expect(read(host, 'version-title')).toEqual(['#88 needs one secret'])
    expect(there('value:CHAT_WEBHOOK_SECRET')).toBe(true)
  })
  it('that isn’t there is said, and nothing is made up', async () => {
    await version('shop-prod', 1)
    expect(read(host, 'no-version')).toEqual(['This version can’t be read: it may be too old, or not here any more.'])
  })
})

describe('one that failed', () => {
  it('says what, the line of the code, how far it got and its last words, in every room', async () => {
    for (const env of Object.values(ROOMS)) {
      await version('shop-prod', 209, undefined, { env })
      expect(read(host, 'failed-title')).toEqual(['site didn’t build'])
      expect(read(host, 'failed-why')).toEqual(['address.tsx, line 41. #208 kept serving.'])
      expect(host.prop('code', 'highlight')).toEqual([41])
      const text = String(host.prop('code', 'text')).split('\n')
      expect(text[41 - Number(host.prop('code', 'startLine'))]).toContain('<StreetFields street={place.street} />')
      expect(read(host, 'says')).toEqual(["Line 41: TS2741: Property 'city' is missing, StreetFields asks for it"])
      expect(read(host, 'stopped')).toEqual(['Build, after 1:06'])
      expect(read(host, 'words').slice(-1)).toEqual(['site left, exit code 1'])
      await host.select('side', 0)
      expect(String(host.prop('code', 'text'))).toContain('<Address value={place.address}')
      expect(host.prop('code', 'highlight') ?? null).toBeNull()
      if (env !== DESK) host.dispose()
    }
  })
  it('shows no code where the log names none, or it can’t be read', async () => {
    await version('cour-prod', 49)
    expect(there('excerpt')).toBe(false)
    expect(read(host, 'failed-why')).toEqual(['Look at its last lines. #47 kept serving.'])
    expect(read(host, 'no-words')).toEqual(['Its log is gone, or it said nothing: logs are kept for 7 days'])
  })
  const alone = (): Worker => {
    const w = worker(world())
    for (const n of [212, 214]) drop(w, 'shop-prod', n)
    const d = w.cloud.deployments['shop-prod'].find((x) => x.number === 208) as Json
    d.current = true
    return w
  }
  it('is tried again when it is the newest, held in production', async () => {
    const w = alone()
    await version('shop-prod', 209, w)
    await host.press('retry')
    expect(writes(w)).toEqual([])
    await hold('retry')
    expect(writes(w)).toEqual(['POST shop-prod/deployments/dep-shop-prod-209/retry'])
    expect(said().slice(-1)).toEqual(['shop production gets #209’s commit again. It goes up as #210'])
  })
  it('has no button for it where the worker can’t write', async () => {
    const w = alone()
    w.without.add('iii-cloud::api::write')
    await version('shop-prod', 209, w)
    expect([there('how-far'), there('retry')]).toEqual([true, false])
  })
  it('isn’t tried again when a newer one came: the page says which', async () => {
    await version('shop-prod', 209)
    expect(there('retry')).toBe(false)
    expect(read(host, 'after')).toEqual(['#214 came after it'])
  })
  it('sends nothing when a newer one came while it was on the screen', async () => {
    const w = alone()
    await version('shop-prod', 209, w)
    w.cloud.deployments['shop-prod'].push(
      deployment({
        n: 210,
        env: 'shop-prod',
        asked: NOW,
        by: 'Leo',
        sha: 'z',
        message: 'Fix',
        status: 'in_progress',
        stage: 0,
      }),
    )
    await hold('retry')
    expect([writes(w), said().slice(-1)]).toEqual([[], ['#210 is newer than #209. Nothing was sent.']])
  })
  it('is handed over as the failure it is', async () => {
    await version('shop-prod', 209, worker(world(), { without: new Set() }))
    await host.press('hand')
    expect(read(host, 'hand-gets')).toEqual(['It gets where it stopped, its last lines and what #209 changed.'])
    await host.press('hand:look')
    await host.tick(100)
    expect(called(host, 'iii-cloud::handoff')).toMatchObject([
      {
        kind: 'ask',
        deployment_id: 'dep-shop-prod-209',
        environment_id: 'shop-prod',
        intent: 'investigate',
      },
    ])
  })
  it('is fixed in a chat the person opens, and never by itself in production', async () => {
    await version('shop-prod', 209, worker(world(), { without: new Set() }))
    await host.press('hand')
    expect(tagged(host, 'hand:')).toEqual(['look', 'prepare'])
    await host.press('hand:prepare')
    await host.tick(100)
    expect(called(host, 'iii-cloud::handoff')).toMatchObject([
      { kind: 'deploy_fix', deployment_id: 'dep-shop-prod-209', reach: 'prepare', intent: 'fix' },
    ])
    expect(host.chats).toMatchObject([{ text: expect.stringMatching(/^\[iii-cloud hand-off hand1\]\n\n#209 /) }])
  })
  it('leads from the first page to what stopped it', async () => {
    const w = alone()
    await open('root', {}, w)
    await host.press('why:failed:dep-shop-prod-209')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'deploy' })
  })
})

describe('going back', () => {
  const back = (to?: string, w?: Worker, options?: Parameters<typeof app>[1]) =>
    open('back', { env: 'cour-prod', ...(to ? { to } : {}) }, w, options)
  it('says what comes back, what stays and what it takes away, in every room', async () => {
    for (const env of Object.values(ROOMS)) {
      await back(undefined, undefined, { env })
      expect(read(host, 'back-title')).toEqual(['Back to #56'])
      expect(read(host, 'returns')[1]).toBe(
        'Code, worker images, config version 8 and the workers of each machine group.',
      )
      expect(read(host, 'stays')[1]).toMatch(/^Data, secrets/)
      expect(read(host, 'effects')[1]).toBe('Migrations run by #57 are not reverted.')
      expect(read(host, 'undone')).toContain('Keep the route history in memory')
      expect(read(host, 'side:56')).toContain('Served 20 hours')
      // What came while each served, one beside the other, from the same count as the words: the bar both have is in neither.
      const drawn = (n: number) => (host.prop(`bars:${n}`, 'series') as number[]).reduce((a, x) => a + x, 0)
      expect([drawn(56), drawn(57)]).toEqual([40_618, 4_730])
      expect((host.prop('bars:56', 'series') as number[]).length).toBeLessThanOrEqual(env === ROOMS.phone ? 24 : 80)
      expect(read(host, 'changes')).toContain('8000 → 5000')
      if (env !== DESK) host.dispose()
    }
  })
  it('goes to the version on the screen, held, then leaves the page', async () => {
    const w = await open('env', { id: 'cour-prod', tab: 'deploys' })
    await host.press('turn:54')
    await host.press('go-back')
    await host.tick(300)
    expect(read(host, 'back-title')).toEqual(['Back to #54'])
    await host.press('hold-back')
    expect(writes(w)).toEqual([])
    await hold('hold-back')
    expect(writes(w)).toEqual(['POST cour-prod/deployments/dep-cour-prod-54/rollback'])
    expect(host.deck.map((p) => p.name)).toEqual(['env'])
  })
  it('walks from one version to another, never past the ones it can be', async () => {
    await back('dep-cour-prod-54')
    await host.press('later')
    await host.tick(200)
    expect(read(host, 'back-title')).toEqual(['Back to #56'])
    expect(host.prop('later', 'enabled')).toBe(false)
    await host.press('earlier')
    expect(read(host, 'back-title')).toEqual(['Back to #54'])
  })
  it('sends nothing when what serves changed meanwhile', async () => {
    const w = await back()
    w.cloud.deployments['cour-prod'].push(
      deployment({
        n: 58,
        env: 'cour-prod',
        asked: NOW,
        by: 'Leo',
        sha: 'q',
        message: 'Fix',
        status: 'in_progress',
        stage: 1,
      }),
    )
    await hold('hold-back')
    expect([writes(w), said().slice(-1)]).toEqual([[], ['#58 is on its way. Nothing was sent.']])
  })
  it('has no button while another is on its way, and says why', async () => {
    await open('back', { env: 'shop-prod' })
    expect(there('hold-back')).toBe(false)
    expect(read(host, 'nowhere')).toEqual(['#214 is on its way or waits for an answer. Going back can come after it'])
  })
  it('has nothing to go back to after a first version', async () => {
    const w = worker(world())
    w.cloud.deployments['docs-prod'] = w.cloud.deployments['docs-prod'].slice(0, 1)
    await open('back', { env: 'docs-prod' }, w)
    expect(read(host, 'nowhere')).toEqual(['There is no earlier version to go back to'])
  })
  it('says when iii cloud doesn’t tell what comes back, and still can', async () => {
    const w = worker(world())
    w.cloud.refused['/rollback'] = { status: 503, code: 'DOWN', message: 'x' }
    await back(undefined, w)
    expect(read(host, 'no-preview')).toEqual(['Couldn’t read what comes back: iii cloud has a problem of its own'])
    expect(there('hold-back')).toBe(true)
  })
  it('never opens a file that holds secrets by its name, and shows the others', async () => {
    await back('dep-cour-prod-54')
    expect(host.find('file:.env.example')).toBeTruthy()
    const files = tagged(host, 'file:')
    expect(files).toContain('notify/photo.ts')
    expect(JSON.stringify(host.find('file:.env.example'))).not.toMatch(/press/)
    expect(JSON.stringify(host.find('file:notify/photo.ts'))).toMatch(/press/)
    expect(called(host, 'iii-cloud::version::file')).toEqual([])
  })
  it('says how many values are hidden in a file, and when one may not be', async () => {
    const w = worker(world())
    const text = (hidden: number) => ({ state: 'text', text: `key: [redacted]\nn: ${hidden}`, cut: false, hidden })
    w.more['iii-cloud::version::file'] = (p) => ({
      path: p.path,
      from: text(1),
      to: text(2),
      unhidden: '`.env` couldn’t be read: a value of it may be shown here.',
    })
    await version('shop-prod', 214, w, { env: DESK })
    await host.tick(300)
    expect(read(host, 'hidden')).toEqual(['2 values hidden'])
    expect(read(host, 'unhidden')).toEqual(['.env couldn’t be read: a value of it may be shown here.'])
  })
  it('says why two versions can’t be compared', async () => {
    const w = worker(world(), {
      more: {
        'iii-cloud::version::changes': () => {
          throw new HostError('NO_FOLDER', 'courier has no folder here.')
        },
      },
    })
    await back(undefined, w)
    expect(read(host, 'changes').slice(-1)[0]).toBe('Couldn’t compare them: courier has no folder here')
  })
})

describe('a lot of it', () => {
  it('draws a hundred versions without holding the page, and reads five pages at most', async () => {
    for (const env of Object.values(ROOMS)) {
      const w = worker(world())
      w.cloud.deployments['shop-dev'] = Array.from({ length: 140 }, (_, i) =>
        deployment({
          n: i + 1,
          env: 'shop-dev',
          asked: at(0, 14) - (140 - i) * 60 * MINUTE,
          took: 60 + (i % 9) * 20,
          by: 'Mira',
          sha: `a${i}`,
          message: `Change ${i}`,
          ...(i % 7 === 3 ? { status: 'failed', stage: 1 } : {}),
          current: i === 139,
        }),
      )
      await deploys('shop-dev', w, { env })
      await host.tick(500)
      expect(read(host, 'deploys-title')).toEqual(['#140 live for 2 h 9 min'])
      const reads = called(host, 'iii-cloud::api').filter((p) => String(p.path).endsWith('/shop-dev/deployments'))
      expect(reads.map((p) => (p.query as Json)?.cursor ?? '').sort()).toEqual(['', '', '20', '40', '60', '80'])
      if (env !== DESK) host.dispose()
    }
  })
})
