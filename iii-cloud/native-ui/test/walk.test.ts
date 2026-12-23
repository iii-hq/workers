/**
 * Every page, in every room and every state a person can be in, with
 * everything on it pressed: no way out to iii cloud's website but the page
 * where a sign-in's code is typed.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, inject, it } from 'vitest'
import { ENV, giveBegin, put } from './begin'
import { app, aside, DESK, FOLD, greedy, nameless, TURNED, tight, type Worker, worker } from './fake'
import { asked, asking, feed, mended, watching, withHands } from './hands'
import { type Json, status, world } from './world'

let host: TestHost
afterEach(() => host.dispose())

const CLOUD = /cloud\.example|cloud\.iii\.dev|console\.iii/
const SIGN_IN = 'https://cloud.example/device'

/** Every text and every property of what is drawn, and what was said over it. */
const shown = () => JSON.stringify([host.tree(), host.toasts, host.menus, host.dialogs, host.shared, host.clipboard])

/** What can be pressed, by its tag: a page changes under the finger, so each is looked for again. */
function buttons(): string[] {
  const out: string[] = []
  const walk = (n: ReturnType<TestHost['tree']>) => {
    if (!n || n.props?.visible === false) return
    const tag = n.props?.testTag
    if (typeof tag === 'string' && /press/.test(JSON.stringify(n.props?.events ?? ''))) out.push(tag)
    for (const all of Object.values(n.slots ?? {})) for (const c of all) walk(c)
  }
  walk(host.tree())
  return [...new Set(out)]
}

const connection = (more: Json): Json => status({ connection: { ...(status().connection as Json), ...more } })
const SCENES: Record<string, () => Worker> = {
  'agents at work': () =>
    withHands(worker(mended(false), { without: new Set() }), () => [asking(), watching({ id: 'hand-2' })], {
      feed: () => feed([asked()]),
    }),
  everything: () => worker(world(), { without: new Set() }),
  'an old worker': () => worker(world(), { status: { ...status(), can: [] } }),
  'signed out': () => worker(world(), { status: connection({ status: 'signed_out', user: null, teams: [] }) }),
  'one key': () => worker(world(), { status: connection({ method: 'api_key' }) }),
  'a code to type': () =>
    worker(world(), {
      status: connection({
        status: 'waiting',
        teams: [],
        device: { user_code: 'ABCD-1234', verification_uri: SIGN_IN, expires_at: '2026-12-18T18:27:00Z' },
      }),
    }),
  'a new project': () => {
    const w = giveBegin(worker(world()))
    put(w.cloud)
    return w
  },
  refused: () => {
    const w = worker(world())
    w.cloud.refused['/projects/summary'] = {
      status: 409,
      code: 'ELSEWHERE',
      message: 'Do it on the website: https://cloud.example/acme. Or open the console.',
    }
    return w
  },
  'everything else refused': () => {
    const w = worker(world(), { without: new Set() })
    for (const end of ['/deployments', '/health', '/logs', '/commits', '/activity', '/machines', '/traffic'])
      w.cloud.refused[end] = { status: 409, code: 'ELSEWHERE', message: 'See https://cloud.example/acme for it.' }
    w.more['iii-cloud::api::write'] = () => ({
      status: 409,
      body: { error: { code: 'ELSEWHERE', message: 'Open https://cloud.example/acme/production to do it.' } },
    })
    return w
  },
}
const PAGES: [string, Json][] = [
  ['root', {}],
  ['needs', {}],
  ['week', {}],
  ['day', {}],
  ['agents', {}],
  ['agent', { id: 'hand-courier-7c1e' }],
  ['agent', { id: 'hand-2' }],
  ['versions', {}],
  ...['cour-prod', 'cour-stg', 'supp-prod', 'shop-prod', 'shop-dev', 'nope'].map((id): [string, Json] => [
    'env',
    { id },
  ]),
  ...['cour-prod', 'shop-prod', 'shop-dev'].map((id): [string, Json] => ['env', { id, tab: 'deploys' }]),
  ...[209, 212, 214, 1].map((n): [string, Json] => ['deploy', { env: 'shop-prod', id: `dep-shop-prod-${n}` }]),
  ['deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }],
  ['back', { env: 'cour-prod' }],
  ['back', { env: 'shop-prod' }],
  ['code', { env: 'cour-prod' }],
  ['new', {}],
  ['env', { id: ENV }],
]

describe('the way out', () => {
  for (const [scene, make] of Object.entries(SCENES))
    for (const [room, env] of Object.entries({ phone: {}, fold: FOLD, desk: DESK }))
      it(`is never to iii cloud’s website: ${scene}, on a ${room}`, async () => {
        for (const [page, params] of PAGES) {
          const menu = { n: 0 }
          const w = make()
          host = await app(w, { env, ui: { actionMenu: () => menu.n } })
          await host.mount(page, params as never)
          await host.tick(300)
          expect(
            [...greedy(host), ...nameless(host), ...aside(host), ...(room === 'phone' ? tight(host) : [])],
            `${page} ${JSON.stringify(params)}`,
          ).toEqual([])
          const pressed = new Set<string>()
          for (let round = 0; round < 60; round++) {
            const next = buttons().find((tag) => !pressed.has(tag))
            if (!next) break
            pressed.add(next)
            await host.press(next).catch(() => undefined)
            await host.tick(50)
            expect(shown().replaceAll(SIGN_IN, '').replaceAll(SIGN_IN.replace('https://', ''), '')).not.toMatch(CLOUD)
            // Where it led is walked by its own turn.
            while (host.deck.length > 1) await host.back()
          }
          for (const url of host.opened)
            expect(url === SIGN_IN ? 'the sign-in' : url).toMatch(/^the sign-in$|^https:\/\/github\.com\//)
          if (scene === 'everything' && page === 'root') expect(pressed.size).toBeGreaterThan(8)
          const last = PAGES[PAGES.length - 1][0] === page
          if (!last) host.dispose()
        }
      })

  it('is as well laid out on a phone on its side', async () => {
    for (const [i, [page, params]] of PAGES.entries()) {
      host = await app(SCENES.everything(), { env: TURNED })
      await host.mount(page, params as never)
      await host.tick(300)
      expect([...greedy(host), ...nameless(host), ...aside(host)], `${page} ${JSON.stringify(params)}`).toEqual([])
      if (i < PAGES.length - 1) host.dispose()
    }
  })

  it('is only the sign-in’s page while a code waits', async () => {
    host = await app(SCENES['a code to type']())
    await host.mount('root')
    await host.tick(200)
    for (const tag of buttons()) await host.press(tag)
    expect(host.opened).toEqual([SIGN_IN])
  })

  it('isn’t written in the bundle', () => {
    const bundle = inject('bundle')
    expect(bundle).not.toMatch(/cloud_url|cloud\.iii\.dev|iii\.dev\/cloud|pageUrl/)
    // The addresses it can make by itself.
    const made = [...bundle.matchAll(/https?:\/\/[a-z0-9.-]+/gi)].map((m) => m[0])
    expect([...new Set(made)].filter((u) => !/github\.com|w3\.org/.test(u))).toEqual([])
  })
})
