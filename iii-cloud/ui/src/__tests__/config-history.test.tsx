// Configuration history (Config1, Phone-Config): the versions, a row's diff, the "against" choice, the Restore rule,
// the empty state, "You" and "a teammate", and a failed read.
import { describe, expect, it } from 'vitest'
import { apiPath } from '../fixtures/base'
import { activityStatus } from '../fixtures/config'
import { byText, click, el, flush, board as mountBoard, text, ui, usePage } from './util'

usePage()

/** The History tab of Secrets & variables. */
const history = () => [...el.querySelectorAll('[role=tab]')].find((t) => t.textContent?.startsWith('History'))
/** The board, with the reads it makes settled, and the History tab open. */
const board = async (...a: Parameters<typeof mountBoard>) => {
  const h = await mountBoard(...a)
  for (let i = 0; i < 5; i++) await flush()
  await click(history())
  return h
}

const section = () => el.querySelector('[aria-label="Configuration history"]') as HTMLElement
const reads = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
  h.calls
    .filter((c) => c.id === 'iii-cloud::api')
    .map(
      (c) =>
        `${c.payload?.path}${c.payload?.query ? `?${new URLSearchParams(c.payload.query as Record<string, string>)}` : ''}`,
    )
const rowOf = (v: string) => section().querySelector(`[aria-label="${v}"]`) as HTMLElement
const toggle = (v: string) => section().querySelector(`[aria-label$="what ${v} changed"]`) as HTMLElement
const changeSelect = async (label: string, value: string) => {
  const s = section().querySelector(`select[aria-label="${label}"]`) as HTMLSelectElement
  s.value = value
  s.dispatchEvent(new Event('change', { bubbles: true }))
  await flush()
  await flush()
}
const links = () => [...section().querySelectorAll('a')].map((a) => a.textContent?.replace(' (opens in a new tab)', ''))

describe('the tab', () => {
  it('is the History tab: its count, what runs now and the link to iii cloud; no fold', async () => {
    await mountBoard('config-history')
    for (let i = 0; i < 5; i++) await flush()
    expect(history()?.textContent).toMatch(/^History\d+$/)
    expect(section()).toBeNull()
    await click(history())
    expect(section().textContent).toContain('v2 is in production · applied')
    expect(section().textContent).toContain('by you')
    expect(links()[0]).toBe('History in iii cloud')
    expect(section().querySelector('.iii-cloud-vrow')).not.toBeNull()
    expect(section().querySelector('button[aria-expanded]:not([aria-label])')).toBeNull()
  })
})

describe('the list', () => {
  it('shows each version with its status, deploy, who, when and the groups it restarted, newest first', async () => {
    await board('config-history')
    expect(section().textContent).toContain('production')
    const [v2, v1] = [rowOf('v2').textContent ?? '', rowOf('v1').textContent ?? '']
    expect(el.textContent?.indexOf('v2')).toBeLessThan(el.textContent?.lastIndexOf('v1') ?? 0)
    expect(v2).toMatch(/v2.*Good.*#53.*You.*19 Nov 14:23.*app.*Now in production/)
    expect(v1).toMatch(/v1.*Good.*#46.*You.*17 Nov 11:27.*ui/)
    expect(rowOf('v2').querySelector('[data-badge]')).toBeNull()
    expect(rowOf('v2').querySelector('.iii-cloud-hist-state .cl-dot')?.getAttribute('data-tone')).toBe('ok')
  })

  it('names the deploy by its number, as a button to its record', async () => {
    await board('config-history')
    expect(rowOf('v2').querySelector('button[aria-label="Open deployment #53"]')?.textContent).toBe('#53')
  })

  it('says You for the person and a teammate for anyone else, never a name or an e-mail', async () => {
    await board('config-history-states')
    expect(rowOf('v2').textContent).toContain('You')
    expect(rowOf('v3').textContent).toContain('a teammate')
    // A version with no one who applied it (applied_by null) is not "by a teammate".
    expect(rowOf('v4').textContent).not.toContain('a teammate')
    expect(rowOf('v4').textContent).not.toContain(' by ')
    expect(section().textContent).not.toMatch(/@|example\.com/)
  })

  it('Failed is alert and Pending is warn: a dot and a word', async () => {
    await board('config-history-states')
    const tone = (v: string) => rowOf(v).querySelector('.iii-cloud-hist-state')
    const dot = (v: string) => tone(v)?.querySelector('.cl-dot')?.getAttribute('data-tone')
    expect([tone('v3')?.textContent, dot('v3')]).toEqual(['Failed', 'alert'])
    expect([tone('v4')?.textContent, dot('v4')]).toEqual(['Pending', 'warn'])
  })
})

describe('the diff', () => {
  it('opens on the newest version: the worker, the key, not set and the value, and the count', async () => {
    const h = await board('config-history')
    const diff = rowOf('v2').querySelector('[aria-label="ade"]')
    expect(diff?.textContent).toContain('http_host')
    expect(diff?.textContent).toContain('not set')
    expect(diff?.textContent).toContain('0.0.0.0')
    expect(rowOf('v2').textContent).toContain('1 change in 1 worker')
    expect(rowOf('v1').querySelector('[aria-label="activity-report"]')).toBeNull()
    expect(reads(h)).toContain(apiPath('/config/versions/2/diff'))
    expect(reads(h)).not.toContain(apiPath('/config/versions/1/diff'))
  })

  it('opening another version reads its diff; a null after shows not set', async () => {
    const h = await board('config-history-states')
    expect(rowOf('v4').textContent).toContain('2 changes in 1 worker')
    expect(rowOf('v4').textContent).toMatch(/tls.*true.*not set/)
    await click(toggle('v3'))
    await flush()
    await flush()
    expect(rowOf('v3').textContent).toContain('2 changes in 2 workers')
    expect(rowOf('v4').querySelector('[aria-label="ade"]')).toBeNull()
    expect(reads(h)).toContain(apiPath('/config/versions/3/diff'))
  })

  it('compares with another version through ?against', async () => {
    const h = await board('config-history-states')
    expect(rowOf('v4').textContent).toContain('v3, the one before')
    await changeSelect('Compare v4 against', '1')
    expect(reads(h)).toContain(`${apiPath('/config/versions/4/diff')}?against=1`)
    expect(rowOf('v4').textContent).toContain('2 changes in 2 workers')
  })
})

describe('restore', () => {
  it('is a button only on a Good version that is not the current one', async () => {
    await board('config-history-states')
    // v4 is Pending, v3 Failed: no link; v2 is the current Good one; v1 is Good and older.
    expect(rowOf('v4').textContent).not.toContain('Restore')
    expect(rowOf('v3').textContent).not.toContain('Restore')
    expect(rowOf('v2').textContent).not.toContain('Restore')
    expect(rowOf('v2').textContent).toContain('Now in production')
    const b = byText('button', 'Restore') as HTMLButtonElement
    expect(rowOf('v1').contains(b)).toBe(true)
    expect(b.getAttribute('aria-label')).toBe('Restore v1')
    expect(links()).toContain('History in iii cloud')
    expect(section().textContent).toContain("A failed version can't be restored.")
  })

  it('writes nothing', async () => {
    const h = await board('config-history-states')
    expect(h.calls.filter((c) => c.id === 'iii-cloud::api::write')).toEqual([])
  })
})

describe('no version yet', () => {
  it("says the environment runs its compose file's settings", async () => {
    await board('manage-settings')
    expect(section().textContent).toContain("No configuration change yet: dev runs its compose file's settings.")
  })
})

describe('a failed read', () => {
  it('shows the usual warning, and the rest of the page stays', async () => {
    await board(
      'config-history',
      {},
      {
        'iii-cloud::api': (p: Record<string, unknown>) =>
          String(p.path).endsWith('/config/versions')
            ? { status: 500, body: { code: 'CLOUD_ERROR', message: '' } }
            : { status: 200, body: { variables: [] } },
      },
    )
    expect(text()).toContain("Couldn't read the configuration history from iii cloud")
    expect(text()).toContain('Secrets & variables')
  })
})

describe('on a phone', () => {
  it('is a card per version with the count, "Against", and the phone footer', async () => {
    ui.narrow = true
    await board('config-history-phone')
    expect(rowOf('v2').textContent).toMatch(/Now in production.*#53 · You · 19 Nov 14:23 · restarted app.*Against/)
    expect(rowOf('v1').textContent).toContain('Restore')
    expect(section().textContent).toContain("Restoring applies a Good version's values again as a new version.")
  })
})

describe('fixtures', () => {
  it('carry no e-mail and no name', () => {
    expect(JSON.stringify(activityStatus.deploys)).not.toMatch(/@/)
  })
})
