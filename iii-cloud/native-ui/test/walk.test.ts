/**
 * Every page, in every room and every state a person can be in, with
 * everything on it pressed: no way out to iii cloud's website but the page
 * where a sign-in's code is typed.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, inject, it } from 'vitest'
import { app, aside, crowded, DESK, FOLD, greedy, nameless, TURNED, tight } from './fake'
import { PAGES, SCENES, SIGN_IN } from './pages'

let host: TestHost
afterEach(() => host.dispose())

const CLOUD = /cloud\.example|cloud\.iii\.dev|console\.iii/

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

describe('the way out', () => {
  // Each page is a test: together they took nearly all the time that one has.
  for (const [scene, make] of Object.entries(SCENES))
    for (const [room, env] of Object.entries({ phone: {}, fold: FOLD, desk: DESK }))
      for (const [page, params] of PAGES)
        it(`is never to iii cloud’s website: ${scene}, on a ${room}, ${page} ${JSON.stringify(params)}`, async () => {
          const menu = { n: 0 }
          const w = make()
          host = await app(w, { env, ui: { actionMenu: () => menu.n } })
          await host.mount(page, params as never)
          await host.tick(300)
          expect(
            [
              ...greedy(host),
              ...nameless(host),
              ...aside(host),
              ...crowded(host),
              ...(room === 'phone' ? tight(host) : []),
            ],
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
            expect(crowded(host), `${page} ${JSON.stringify(params)}, ${next}`).toEqual([])
            // Where it led is walked by its own turn.
            while (host.deck.length > 1) await host.back()
          }
          for (const url of host.opened)
            expect(url === SIGN_IN ? 'the sign-in' : url).toMatch(/^the sign-in$|^https:\/\/github\.com\//)
          if (scene === 'everything' && page === 'root') expect(pressed.size).toBeGreaterThan(8)
        })

  it('is as well laid out on a phone on its side', async () => {
    for (const [i, [page, params]] of PAGES.entries()) {
      host = await app(SCENES.everything(), { env: TURNED })
      await host.mount(page, params as never)
      await host.tick(300)
      expect(
        [...greedy(host), ...nameless(host), ...aside(host), ...crowded(host)],
        `${page} ${JSON.stringify(params)}`,
      ).toEqual([])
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
