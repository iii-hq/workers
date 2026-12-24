/**
 * What is inside an environment, in every room and every state a person can
 * be in, with everything on it pressed: nothing breaks, nothing kept comes
 * out, nothing leads to a website or speaks of money, and a tap alone changes
 * nothing that serves.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, aside, called, crowded, DESK, FOLD, greedy, nameless, tight } from './fake'
import { SECRET } from './inside'
import { ALL, INSIDE, SOME } from './pages'
import { LINK } from './stores'
import type { Json } from './world'

let host: TestHost
afterEach(() => host.dispose())

const CLOUD = /cloud\.example|cloud\.iii\.dev|console\.iii/
const MONEY = /[$€£]|\b(plans?|price|pricing|billing|invoice|upgrade|trial|tier|credits?)\b/i
/** Every text of what is drawn or was said. */
const words = (): string => {
  const out: string[] = []
  const walk = (n: unknown): void => {
    if (typeof n === 'string') out.push(n)
    else if (Array.isArray(n)) n.forEach(walk)
    else if (n && typeof n === 'object' && (n as { props?: Json }).props?.visible !== false)
      for (const [k, v] of Object.entries(n)) if (!/^(testTag|type|id|key|events|tone|icon|role|kind)$/.test(k)) walk(v)
  }
  walk([host.tree(), host.toasts, host.dialogs, host.menus])
  return out.filter((t) => t !== '$item' && !t.startsWith('$item.')).join('\n')
}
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
/** What a tap may ask for: what serves nobody until it is held, and a file or a copy, which change nothing. */
const DRAFT = /\/config\/draft|\/resources\/[^/]+\/(exports|backup)|\/domains\/[^/]+\/check$/

describe('the inside of an environment', () => {
  for (const [scene, make] of Object.entries(INSIDE))
    for (const [room, env] of Object.entries({ phone: {}, fold: FOLD, desk: DESK }))
      it(`holds: ${scene}, on a ${room}`, async () => {
        for (const [i, [page, params]] of (/^everything|refused$/.test(scene) ? ALL : SOME).entries()) {
          const where = `${page} ${JSON.stringify(params)}`
          if (i) host.dispose()
          host = await app(make(), { env })
          await host.mount(page, params as never)
          await host.tick(400)
          expect(words().length, where).toBeGreaterThan(0)
          expect(
            [
              ...greedy(host),
              ...nameless(host),
              ...aside(host),
              ...crowded(host),
              ...(room === 'phone' ? tight(host) : []),
            ],
            where,
          ).toEqual([])
          const pressed = new Set<string>()
          for (let round = 0; round < 40; round++) {
            const next = buttons().find((tag) => !pressed.has(tag))
            if (!next) break
            pressed.add(next)
            await host.press(next).catch(() => undefined)
            await host.tick(50)
            const all = words()
            expect(all, `${where}, ${next}`).not.toMatch(CLOUD)
            expect(all, `${where}, ${next}`).not.toMatch(MONEY)
            expect(all, `${where}, ${next}`).not.toMatch(/undefined|NaN|\[object|—|(^|\s)-\d+ (more|of|request|time)/)
            expect(crowded(host), `${where}, ${next}`).toEqual([])
            while (host.deck.length > 1) await host.back()
          }
          const written = called(host, 'iii-cloud::api::write').map((p) => String(p.path))
          expect(
            written.filter((p) => p.includes('-prod/') && !DRAFT.test(p)),
            where,
          ).toEqual([])
          // Where nobody but the team looks, a value is taken away in two taps, and given again in one.
          const saved = called(host, 'iii-cloud::values::save').map((p) => String(p.environment_id))
          expect(
            saved.filter((id) => id.endsWith('-prod')),
            where,
          ).toEqual([])
          if (scene === 'an old worker') expect([written, saved], where).toEqual([[], []])
          expect(
            host.opened.filter((u) => !u.startsWith('https://github.com/') && u !== LINK),
            where,
          ).toEqual([])
          expect([host.exceptions, host.violations], where).toEqual([[], []])
          const kept = JSON.stringify([host.tree(), host.toasts, host.logs, host.clipboard, [...host.storage.values()]])
          expect(kept, where).not.toContain(SECRET)
        }
      })
})

describe('a worker that can’t write', () => {
  it('has no way back to a version, nor to stop one that is going live', async () => {
    host = await app(INSIDE['an old worker']())
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(300)
    expect(host.findAll('requests').length).toBeGreaterThan(0)
    expect(host.findAll('back:cour-prod')).toEqual([])
    // Nor is one promised in words.
    expect(host.findAll('back-line')).toEqual([])
    host.dispose()
    host = await app(INSIDE['an old worker']())
    await host.mount('back', { env: 'cour-prod' })
    await host.tick(300)
    expect(host.findAll('back-title').length).toBe(1)
    expect(host.findAll('hold-back')).toEqual([])
    host.dispose()
    host = await app(INSIDE['an old worker']())
    await host.mount('env', { id: 'cour-prod', tab: 'deploys' })
    await host.tick(300)
    expect(host.findAll('turns').length).toBe(1)
    expect(host.findAll('go-back')).toEqual([])
    host.dispose()
    host = await app(INSIDE['an old worker']())
    await host.mount('deploy', { env: 'shop-prod', id: 'dep-shop-prod-214' })
    await host.tick(300)
    expect(host.findAll('cancel:dep-shop-prod-214')).toEqual([])
  })
})
