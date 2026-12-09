// "Next: live deploys", boards 2, 3 and 4 of the canvas: what is watched for 10 minutes after Live, rolling back from
// the page, and a deployment that did not start here. Each fixture is the board's own sample data at the board's clock.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { apiPath } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { boards } from '../fixtures/index'
import { ELSEWHERE_AT, WATCHING_AT } from '../fixtures/overview'
import { barParts, took } from '../model'
import { board, btn, click, cloudAnswers, el, flush, row, usePage, where } from './util'

usePage()
afterEach(() => vi.useRealTimers())

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
/** Only the clock is the board's; timers stay real. */
const at = (ms: number) => {
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(ms)
}
const rows = () => [...el.querySelectorAll('li.iii-cloud-dep')]
const rowOf = (n: number) => rows().find((r) => r.textContent?.startsWith(`#${n}`))
const card = () => el.querySelector('section[aria-label=Next]')?.textContent ?? ''
const reads = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api').map((c) => String(c.payload?.path))
const dialog = () => el.querySelector('[role=dialog]')

describe('board 2: #6 went live and is watched for 10 minutes', () => {
  it('the warn card, the watch panel and the list, as the board says them', async () => {
    at(WATCHING_AT)
    const h = await board('next-watching')
    await settle()
    expect(card()).toContain('search keeps restarting since #6 went live')
    expect(card()).toContain(
      'Out of memory 3 times in 5 minutes. Calls to search fail while it restarts; the other 10 workers are fine.',
    )
    expect(btn('Fix with your agent')).toBeTruthy()
    expect(btn('Roll back to #5')).toBeTruthy()

    // The watch sits quietly in the deployment's tile: a mark at each restart, one line, and only who restarted.
    const strip = el.querySelector(
      '[aria-label="dev deployment"] section[aria-label="Watching #6 for its first 10 minutes"]',
    )
    expect(strip?.closest('.iii-cloud-deptile')).not.toBeNull()
    expect(strip?.textContent).toContain('Watching its first 10 minutes · 3 restarts · 4 min left')
    expect([...el.querySelectorAll('.iii-cloud-watch-mark')].map((m) => m.getAttribute('title'))).toEqual([
      'search restarted at 14:36',
      'search restarted at 14:37',
      'search restarted at 14:39',
    ])
    expect(el.querySelector('.iii-cloud-watch-bar')?.getAttribute('title')).toBe('14:34 live, 14:44 the end')
    // The healthy workers stay in the Workers panel.
    expect([...(strip?.querySelectorAll('.iii-cloud-wchip') ?? [])].map((c) => c.textContent)).toEqual([
      'search · 3 restarts',
    ])
    expect(el.querySelector('section[aria-label="Live now"]')).toBeNull()
    // While the window is open the machines and the health are read once; the machines stream and its snapshots follow (follow.test.tsx).
    expect(reads(h).filter((p) => /\/(machines|health)$/.test(p)).length).toBe(2)
    // The log counts beside Logs are read in the window too: they do not vanish for its 10 minutes.
    expect(reads(h).filter((p) => /logs\/histogram$/.test(p)).length).toBe(1)

    // The deployments are their own place (canvas Ov6): there, then back to the overview.
    await click(btn('View deployments'))
    await settle()
    expect(rows().map((r) => r.querySelector('.iii-cloud-mono')?.textContent)).toEqual(['#6', '#5', '#3', '#2'])
    expect(rowOf(6)?.textContent).toContain('3 min 14 s')
    expect(rowOf(5)?.textContent).toContain('3 min 12 s')
    expect(rowOf(3)?.textContent).toContain('2 min 50 s')
    expect(rowOf(2)?.textContent).toContain('2 min 26 s')
    // A bar on each row, to one scale; the stop is the only red one.
    expect(el.querySelectorAll('li.iii-cloud-dep .iii-cloud-sbar[data-size="row"]')).toHaveLength(4)
    expect(rowOf(2)?.querySelector('[data-state=failed]')).not.toBeNull()
    expect(rowOf(6)?.querySelector('.iii-cloud-sbar')?.hasAttribute('data-past')).toBe(false)
    expect(rowOf(5)?.querySelector('.iii-cloud-sbar')?.hasAttribute('data-past')).toBe(true)
    // Every row has Open; "Roll back" sits beside it on the previous deploy that went live, and only there.
    expect([...el.querySelectorAll('li.iii-cloud-dep button')].map((b) => b.getAttribute('aria-label'))).toEqual([
      'Open deployment #6',
      'Open deployment #5',
      'Roll back to #5',
      'Open deployment #3',
      'Open deployment #2',
    ])
    await click(row('Overview'))
    await settle()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::api::write')).toEqual([])
  })

  it('after the 10 minutes the watch is over: the deployment card is back and the machines are read once', async () => {
    at(WATCHING_AT + 5 * 60_000)
    const h = await board('next-watching')
    await settle()
    expect(el.querySelector('section[aria-label^="Watching"]')).toBeNull()
    expect(el.querySelector('section[aria-label="dev deployment"]')).not.toBeNull()
    expect(card()).not.toContain('keeps restarting')
    expect(reads(h).filter((p) => /machines/.test(p))).toHaveLength(1)
  })
})

describe('board 3: roll back from the page', () => {
  it('says what comes back and what stays, and confirms only through the page’s own write', async () => {
    at(WATCHING_AT)
    const h = await board(
      'next-rollback',
      {},
      { 'iii-cloud::api::write': () => ({ status: 201, body: { id: 'dep-7', number: 7 } }) },
    )
    await settle()
    expect(boards['next-rollback'].dialog).toBe(true)
    expect(dialog()).toBeNull()
    await click(btn('Roll back to #5'))
    await settle()
    const d = dialog()?.textContent ?? ''
    expect(d).toContain('Roll back dev to #5?')
    expect(d).toContain('#5 comes back as a new deployment. dev keeps serving #6 until it is live.')
    expect(d).toContain('Live now#69c04e7fSearch: rank by starssearch restarting')
    expect(d).toContain('Comes back#54e1a9b2Drop the separate web containerlive 12 h before #6')
    expect(d).toContain('A deploy, like #6')
    expect(d).toContain('3 min 14 s')
    expect(d).toContain('This rollback')
    expect(d).toContain('about 1 min')
    expect(d).toContain("Nothing to build: iii cloud starts #5's images again.")
    expect(d).toContain('Comes back from #5')
    for (const i of ['Code', 'Worker images', 'Config version 4', 'Which workers run in each group'])
      expect(d).toContain(i)
    expect(d).toContain('Stays as it is now')
    for (const i of ['Data and secrets', 'Resources added after #5', 'Group sizes and replicas']) expect(d).toContain(i)
    expect(d).toContain('Migrations run by #6 are not reverted.')
    expect(d).toContain("Only you can confirm this. Your agent can't.")
    // The preview was read; nothing was changed by looking.
    expect(reads(h)).toContain(apiPath('/deployments/dep-5/rollback', DEV.id))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::api::write')).toEqual([])

    // Cancel changes nothing.
    await click([...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Cancel'))
    expect(dialog()).toBeNull()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::api::write')).toEqual([])

    await click(btn('Roll back to #5'))
    await settle()
    await click([...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Roll back to #5'))
    await settle()
    const writes = h.calls.filter((c) => c.id === 'iii-cloud::api::write')
    expect(writes).toHaveLength(1)
    expect(writes[0].payload).toMatchObject({
      method: 'POST',
      path: apiPath('/deployments/dep-5/rollback', DEV.id),
    })
    expect(dialog()).toBeNull()
  })
})

describe('board 3: a rollback preview that failed', () => {
  it('offers Try again, which reads the preview again', async () => {
    at(WATCHING_AT)
    const h = await board('next-rollback', {}, {})
    await settle()
    let n = 0
    const preview = apiPath('/deployments/dep-5/rollback', DEV.id)
    h.host.iii.call = ((id: string, payload?: Record<string, unknown>) =>
      id === 'iii-cloud::api' && payload?.path === preview && ++n === 1
        ? Promise.resolve({ status: 500, body: { code: 'BOOM', message: 'It broke.' } })
        : Promise.resolve({ status: 200, body: boards['next-rollback'].cloud?.[preview] })) as never
    await click(btn('Roll back to #5'))
    await settle()
    expect([...(dialog()?.querySelectorAll('button') ?? [])].some((b) => b.textContent === 'Try again')).toBe(true)
    await click([...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Try again'))
    await settle()
    expect(dialog()?.textContent).toContain('Comes back from #5')
  })
})

describe('board 4: a deployment that did not start here', () => {
  it('the Next card says who pushed, Live now and the list show it going, a rollback reads "nothing built"', async () => {
    at(ELSEWHERE_AT)
    const h = await board('next-elsewhere')
    await settle()
    expect(card()).toContain("bruno pushed to dev's branch, and it's deploying without a check")
    expect(card()).toContain("5d0e3aa Add slow-query stats, as deployment #8. dev serves #7 until it's live.")
    expect(card()).toContain('2 min 40 s so far')
    expect(card()).toContain('about 30 s left')
    expect(card()).toContain('Starting the workers, 9 of 11 up')
    expect(el.querySelector('section[aria-label=Next] .iii-cloud-avatar')?.textContent).toBe('b')
    expect(el.querySelector('section[aria-label=Next] .iii-cloud-sbar[data-size="card"]')).not.toBeNull()
    expect(el.querySelector('section[aria-label=Next] [data-state=run]')).not.toBeNull()

    const live = el.querySelector('section[aria-label="dev deployment"]')?.textContent ?? ''
    expect(live).toContain('#7, your rollback to #5, since 14:41')
    expect(el.querySelector('section[aria-label="Workers"]')?.textContent).toContain('11 of 11 up')

    expect(el.querySelector('section[aria-label=Next] .iii-cloud-next-label')?.textContent).toBe('Next')
    // No board draws how dev deploys beside the card (Ov1-Ov4).
    expect(live).not.toContain('Deploys from')
    expect(el.querySelector('section[aria-label=Next] .iii-cloud-next-aside')).toBeNull()
    // Going: no way back is drawn; the window of #7 is long over, so nothing is watched: the machines are read once.
    expect(btn('Roll back to #5')).toBeNull()
    expect(el.querySelector('section[aria-label^="Watching"]')).toBeNull()
    expect(reads(h).filter((p) => /machines/.test(p))).toHaveLength(1)

    await click(btn('View deployments'))
    await settle()
    expect(rows().map((r) => r.querySelector('.iii-cloud-mono')?.textContent)).toEqual(['#8', '#7', '#6', '#5'])
    expect(rowOf(8)?.textContent).toContain('Deploying')
    expect(rowOf(8)?.textContent).toContain('16:10 · a push to GitHub by bruno')
    expect(rowOf(8)?.textContent).toContain('2 min 40 s')
    expect(rowOf(7)?.textContent).toContain('Rolled back to #5')
    expect(rowOf(7)?.textContent).toContain('14:41 · you, from this page · nothing built')
    expect(rowOf(7)?.textContent).toContain('58 s')
    expect(rowOf(5)?.textContent).toContain('02:18 · you, from this machine · live again as #7')
    await click(row('Overview'))
    await settle()

    await click(btn('Watch deployment #8'))
    await settle()
    expect(where()).toBe('Home / registry · dev / Check')
  })

  it('a rollback draws no build: four stages, to what they took', async () => {
    const seven = boards['next-elsewhere'].status.deploys.find((d) => d.number === 7)!
    expect(barParts(seven, {}, ELSEWHERE_AT).map((p) => [p.key, p.ms, p.state])).toEqual([
      ['plan', 2000, 'done'],
      ['data', 4000, 'done'],
      ['workers', 41000, 'done'],
      ['routes', 11000, 'done'],
    ])
  })
})

describe('took', () => {
  it('says hours past an hour (a push that expired after a day)', () => {
    expect(took(58_000)).toBe('58 s')
    expect(took(194_000)).toBe('3 min 14 s')
    expect(took(86_410_000)).toBe('24 h')
    expect(took(3_900_000)).toBe('1 h 5 min')
  })
})

describe('a /health answer without workers', () => {
  const noWorkers = { status: 'healthy', checked_at: '2026-12-01T08:00:00Z' }
  for (const id of ['next-watching', 'next-deploying', 'manage-home'] as const) {
    it(`${id}: the page still renders, no panel is replaced by an error`, async () => {
      at(WATCHING_AT)
      const quiet = vi.spyOn(console, 'error').mockImplementation(() => undefined)
      const b = boards[id] as { cloud: Record<string, unknown> }
      await board(id, {}, cloudAnswers({ ...b.cloud, [apiPath('/health', DEV.id)]: noWorkers }))
      await settle()
      quiet.mockRestore()
      expect(el.textContent).not.toContain("can't be shown")
      expect(el.textContent).not.toContain('This part of the page')
    })
  }
})
