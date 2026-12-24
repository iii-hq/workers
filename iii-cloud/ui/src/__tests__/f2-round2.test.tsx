// Fix round 2, stream F2: the deploy / check / values / secrets page. One block per finding, each failing before its fix.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { checkBar, failureBar } from '../agentView'
import { needsYou } from '../findings'
import { agent, base, check, ENV, request } from '../fixtures/base'
import { valueItem } from '../fixtures/values'
import { Guard, useLeave } from '../parts'
import type { Status, Values } from '../types'
import { fakeHost } from './host'
import { btn, click, el, flush, root, text, usePage } from './util'

usePage()

const read = (items: ReturnType<typeof valueItem>[]) => ({ items }) as unknown as Values
// Vite stubs a stylesheet import in tests: read the file itself.
const node = (
  globalThis as unknown as {
    process: { cwd: () => string; getBuiltinModule: (n: string) => { readFileSync: (p: string, e: string) => string } }
  }
).process
const css = (f: string) => node.getBuiltinModule('node:fs').readFileSync(`${node.cwd()}/src/css/${f}`, 'utf8')

describe('UX-01 / CR-8: one count of what iii cloud lacks', () => {
  const wait = { ...request('DATABASE_URL', 'ask', 'waiting', 'My own database.'), external: true }
  const s = { ...base, check: null, secrets: [wait] } as Status

  it('a waiting request for a name iii cloud has is not missing', () => {
    expect(needsYou(s, null).cloud).toEqual(['DATABASE_URL'])
    const done = needsYou(s, read([valueItem('DATABASE_URL', { in_cloud: 'set', need: 'required' })]))
    expect(done.cloud).toEqual([])
    expect(done.values).toEqual([])
  })

  it('names only this machine lacks do not count once Deploy is open', () => {
    const here = valueItem('API_KEY', { in_cloud: 'set', need: 'required', here: 'unset' })
    const open = { ...base, secrets: [], check: { ...check(true, true), deployable: true } } as Status
    expect(needsYou(open, read([here])).local).toEqual([])
    const shut = { ...open, check: { ...open.check!, ready: false, deployable: false } } as Status
    expect(needsYou(shut, read([here])).local).toEqual(['API_KEY'])
  })
})

describe('a stale agent says so (UX-09)', () => {
  const gone = { ...agent('waiting_for_you'), unreachable: true }
  const s = { ...base, agent: gone } as Status
  const h = fakeHost(s)

  it("the check's bar says it cannot reach the chat, with when it last heard", () => {
    const bar = checkBar({
      host: h.host,
      status: s,
      now: Date.now(),
      replaced: false,
      engaged: true,
      asks: false,
      ready: false,
      running: false,
      problems: 1,
      locks: 1,
      left: 1,
      others: [],
      byYou: false,
      nudge: null,
      canAsk: true,
      ask: () => undefined,
    })
    expect(bar?.title).toMatch(/^Can't reach your agent's chat · last heard /)
    expect(bar?.title).not.toContain('part is done')
    expect(String(bar?.sub ?? '')).not.toContain('Keep path://')
  })

  it("the failed deployment's bar says it too", () => {
    const f = { ...s, agent: { ...gone, kind: 'deploy_fix' as const } } as Status
    expect(failureBar(h.host, f, Date.now())?.title).toMatch(/^Can't reach your agent's chat/)
  })
})

describe('Sign out is never a dead button while the page is locked (item 1)', () => {
  it('Sign out runs after its confirmation although a sign-in is wanted', async () => {
    const locked = {
      ...base,
      check: {
        ...check(false, true),
        run: { ...check(false, true).run!, status: 'running' as const },
        problems: [{ ...check(false, true).problems[0], code: 'SIGN_IN_REQUIRED' }],
      },
    } as Status
    const h = fakeHost(locked)
    const run = vi.fn()
    function Probe() {
      const { leave, dialog } = useLeave(h.host, locked)
      return (
        <>
          <button type="button" onClick={() => leave('Sign out', run, true)}>
            go
          </button>
          {dialog}
        </>
      )
    }
    await act(async () => root.render(<Probe />))
    await click(btn('go'))
    const confirm = [...document.querySelectorAll('[role=alertdialog] button, [role=dialog] button')].find(
      (b) => b.textContent === 'Sign out',
    )
    expect(confirm).toBeTruthy()
    await click(confirm)
    expect(run).toHaveBeenCalledTimes(1)
  })
})

describe("Guard's Try again reads the shared feeds again (item 16)", () => {
  it('asks the worker for a fresh status', async () => {
    const h = fakeHost(base)
    let boom = true
    const Bad = () => {
      if (boom) throw new Error('bad answer')
      return <p>fine</p>
    }
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    await act(async () =>
      root.render(
        <Guard host={h.host} what="Panel">
          <Bad />
        </Guard>,
      ),
    )
    const before = h.calls.filter((c) => c.id === 'iii-cloud::status').length
    boom = false
    await click(btn('Try again'))
    await flush()
    quiet.mockRestore()
    expect(text()).toContain('fine')
    expect(h.calls.filter((c) => c.id === 'iii-cloud::status').length).toBeGreaterThan(before)
  })
})

describe('styles', () => {
  it("UX-18: the rollback's own note no longer reuses the retry dialog's class", () => {
    const manage = css('manage.css')
    expect(manage).toContain('.iii-cloud-rb-barnote {\n  grid-column: 2 / 4;')
    expect(manage).not.toMatch(/\.iii-cloud-rb-note \{\n {2}grid-column/)
  })

  it("a phone's rows drop the heads, the stages, the duration and the source", () => {
    const phone = css('deploys.css').split('@container iii-cloud-mng (max-width: 639px)')[2]
    expect(phone).toMatch(/\.iii-cloud-dephead,[^{]*\.iii-cloud-dep-pips,[^{]*\{\s*display: none/)
  })

  it("the agent's button is read on the card, and a deployment's buttons go under its title (D-140)", () => {
    const agents = css('overview.css').match(
      /\.iii-cloud-next-actions\[data-auto\] > button:first-child \{([^}]*)\}/,
    )?.[1]
    expect(agents).toContain('background: transparent;')
    expect(agents).toContain('color: var(--color-ink);')
    expect(css('deploys.css')).toMatch(/\.iii-cloud-rec-head \{[^}]*flex-wrap: wrap;/)
    expect(css('deploys.css')).toMatch(/\.iii-cloud-rec-title \{[^}]*flex: 1 1 240px;/)
    // A notice's text keeps its width, and its button goes under it when both don't fit (D-218).
    expect(css('legacy.css')).toMatch(/\.iii-cloud-notice \{[^}]*flex-wrap: wrap;/)
    expect(css('legacy.css')).toMatch(/\.iii-cloud-notice > div:first-of-type \{[^}]*flex: 1 1 min\(220px,/)
  })

  it("Home's question is clamped to two lines", () => {
    expect(css('manage.css')).toMatch(/\.iii-cloud-clamp2 \{[^}]*-webkit-line-clamp: 2/)
  })
})

void ENV
void el

describe('UX-01 on the Overview: a waiting request for a name iii cloud has', () => {
  it('reads the values, so the Overview does not count the name as missing', async () => {
    const { mount, ctx, cloudAnswers } = await import('./util')
    const wait = { ...request('DATABASE_URL', 'ask', 'waiting', 'My own database.'), environment_id: ENV.id }
    const { serving5 } = await import('../fixtures/deploy')
    // Deployed before: the Overview used to read values only before a first deploy.
    const s = {
      ...base,
      check: { ...check(false, true), environment_id: ENV.id },
      secrets: [wait],
      deploys: [{ ...serving5, environment_id: ENV.id }],
    } as Status
    const values = {
      ...read([valueItem('DATABASE_URL', { in_cloud: 'set', need: 'required' })]),
      environment_id: ENV.id,
    }
    const h = await mount(s, ctx({ at: 'env', env: ENV.id }), { ...cloudAnswers({}), 'iii-cloud::values': values })
    for (let i = 0; i < 6; i++) await flush()
    expect(h.calls.some((c) => c.id === 'iii-cloud::values')).toBe(true)
    expect(text()).not.toContain("iii cloud doesn't have yet")
  })
})
