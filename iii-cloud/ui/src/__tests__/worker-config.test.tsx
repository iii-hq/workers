// Worker config (third line tab of Secrets & variables): the fields by worker with their layer, typed edits and the
// bar of changes not applied, Apply (draft, then apply expecting the read version; a 409 offers to read again),
// Restore in History, the tab's count, and that a credential's value is never shown or sent.
import { describe, expect, it } from 'vitest'
import { apiPath } from '../fixtures/base'
import { configDiff, configVersions, config as fixtureConfig } from '../fixtures/cloud-data'
import { DEV, boards as settingsBoards } from '../fixtures/settings'
import type { Call } from './host'
import { board, btn, click, cloudAnswers, el, flush, text, type, usePage } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const tabs = () => [...el.querySelectorAll('[aria-label="Secrets & variables views"] [role=tab]')]
const open = (name: string) => click(tabs().find((t) => t.textContent?.startsWith(name)))
const writes = (calls: Call[]) =>
  calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload as Record<string, unknown>)
const bar = () => el.querySelector('[aria-label="Changes not applied"]') as HTMLElement | null
const field = (id: string) => el.querySelector(`#${id}`) as HTMLInputElement | HTMLTextAreaElement

/** The fixture's config with a credential-shaped literal added to `http`. */
const withSecret = () => ({
  ...fixtureConfig,
  workers: fixtureConfig.workers.map((w) =>
    w.name === 'http'
      ? {
          ...w,
          fields: [
            ...w.fields,
            {
              key: 'auth.api_key',
              value: 'sk-live-ABC123',
              draft: 'sk-live-ABC123',
              source: 'ui',
              editable: true,
              applies: 'live',
            },
          ],
        }
      : w,
  ),
})

type Answer = () => { status: number; body: unknown }
type Opts = { config?: unknown; apply?: Answer; draft?: Answer }
const mountConfig = async ({ config = withSecret(), apply, draft }: Opts = {}) => {
  const reads = cloudAnswers({
    ...settingsBoards['secrets-place'].cloud,
    [apiPath('/config', DEV.id)]: config,
    [apiPath('/config/versions', DEV.id)]: configVersions,
    [apiPath('/config/versions/11/diff', DEV.id)]: { from: 12, to: 11, changes: configDiff.changes },
    [apiPath('/config/versions/1/diff', DEV.id)]: { from: 12, to: 1, changes: configDiff.changes },
  })
  const h = await board(
    'secrets-place',
    {},
    {
      ...reads,
      'iii-cloud::api::write': (p: Record<string, unknown>) => {
        const path = String(p.path)
        if (path.endsWith('/config/draft')) return draft?.() ?? { status: 200, body: config }
        if (path.endsWith('/config/apply'))
          return apply?.() ?? { status: 201, body: { ...configVersions.versions[0], number: 13 } }
        if (path.includes('/restore'))
          return apply?.() ?? { status: 201, body: { ...configVersions.versions[0], number: 13 } }
        return { status: 404, body: { code: 'NOT_FOUND', message: 'No.' } }
      },
    },
  )
  await settle()
  await open('Worker config')
  await settle()
  return h
}

describe('the fields', () => {
  it('are grouped by worker, with the API words for the layer and when a change applies', async () => {
    await mountConfig()
    expect(text()).toContain('http')
    expect(text()).toContain('queue')
    expect(text()).toContain('cors.allowed_origins')
    expect(text()).toContain('Set here')
    expect(text()).toContain('Managed by iii cloud')
    expect(text()).toContain('Default')
    expect(text()).toContain('On the next deployment')
    // A list is a text area of JSON, a number a short field, a managed value read-only.
    expect(field('wc-http-cors_allowed_origins').tagName).toBe('TEXTAREA')
    expect((field('wc-queue-adapter_config_max_attempts') as HTMLInputElement).inputMode).toBe('decimal')
    expect(field('wc-http-port').tagName).toBe('PRE')
  })

  it('never show a credential literal, and it is not editable here', async () => {
    await mountConfig()
    expect(text()).not.toContain('sk-live-ABC123')
    expect(el.innerHTML).not.toContain('sk-live-ABC123')
    expect(text()).toContain('A credential is set as a secret, never here.')
  })
})

describe('the pending bar and the count', () => {
  it('a typed value opens the bar and turns the count amber; Names keeps its own bar to itself', async () => {
    await mountConfig()
    // The fixture's draft already stages http's cors list (someone saved it): that is one change not applied.
    expect(bar()?.textContent).toContain('1 change not applied')
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    expect(bar()?.textContent).toContain('2 changes not applied')
    expect(bar()?.textContent).toContain('queue.adapter.config.max_attempts 3 → 5')
    expect(btn('Apply as v13')?.getAttribute('data-variant')).toBe('primary')
    const tab = tabs().find((t) => t.textContent?.startsWith('Worker config'))
    expect(tab?.textContent).toBe('Worker config2 unapplied')
    expect(tab?.querySelector('.cl-count')?.getAttribute('data-tone')).toBe('warn')
    // The environment's own Secrets & variables tab says it too.
    expect(el.querySelector('.cl-tabs [role=tab][aria-selected=true]')?.textContent).toBe(
      'Secrets & variables2 unapplied',
    )
    expect(el.querySelector('.iii-cloud-set-unsaved')).toBeNull()
    // Names: its own bar only (values typed there), never this one.
    await open('Names')
    expect(bar()).toBeNull()
    await type(el.querySelector('#need-SESSION_SECRET'), 'sk_1')
    expect(el.querySelector('.iii-cloud-set-unsaved')?.textContent).toContain('1 value not saved')
    await open('Worker config')
    expect(el.querySelector('.iii-cloud-set-unsaved')).toBeNull()
    expect(bar()?.textContent).toContain('2 changes not applied')
    expect(field('wc-queue-adapter_config_max_attempts').value).toBe('5')
  })

  it('Review diff lists the changes; a value of the wrong type is refused in place and blocks Apply', async () => {
    const h = await mountConfig()
    await type(field('wc-queue-adapter_config_max_attempts'), 'five')
    expect(text()).toContain('adapter.config.max_attempts is not valid JSON.')
    expect(bar()?.textContent).toContain('1 field to fix first')
    await click(btn('Apply as v13'))
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    await click(btn('Review diff'))
    expect(el.querySelector('[aria-label="What Apply changes"]')?.textContent).toContain('3 → 5')
    expect(writes(h.calls)).toEqual([])
  })

  it('Discard drops what was typed without a write when the draft was not staged', async () => {
    const h = await mountConfig({ config: { ...fixtureConfig, workers: [fixtureConfig.workers[1]] } })
    await type(field('wc-queue-adapter_config_max_attempts'), '9')
    await click(btn('Discard'))
    await settle()
    expect(bar()).toBeNull()
    expect(writes(h.calls)).toEqual([])
  })
})

describe('Apply', () => {
  const quiet = { ...fixtureConfig, draft_changed: false, workers: [fixtureConfig.workers[1]] }

  it('saves the typed fields as the draft, then applies expecting the version it read', async () => {
    const h = await mountConfig({ config: quiet })
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    await click(btn('Apply as v13'))
    const dialog = el.querySelector('[role=alertdialog]')
    expect(dialog?.textContent).toContain('Apply config v13 to')
    expect(dialog?.textContent).toContain('on top of v12')
    expect(writes(h.calls)).toEqual([])
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Apply as v13'))
    await settle()
    const w = writes(h.calls)
    expect(w.map((x) => `${x.method} ${String(x.path).replace(/.*environments\/[^/]+/, '')}`)).toEqual([
      'PATCH /config/draft',
      'POST /config/apply',
    ])
    expect(w[0].body).toEqual({ workers: { queue: { 'adapter.config.max_attempts': 5 } } })
    expect(w[1].body).toEqual({ expected_version: 12 })
    expect(text()).toContain('Applied as v13.')
  })

  it('a 409 says the config moved, applies nothing and offers to read it again', async () => {
    const h = await mountConfig({
      config: quiet,
      apply: () => ({ status: 409, body: { code: 'CONFIG_CONFLICT', message: 'The config changed.' } }),
    })
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    await click(btn('Apply as v13'))
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Apply as v13'))
    await settle()
    expect(text()).toContain('The config moved while you were editing')
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    expect(field('wc-queue-adapter_config_max_attempts').value).toBe('5')
    const reads = () =>
      h.calls.filter((c) => c.id === 'iii-cloud::api' && String(c.payload?.path).endsWith('/config')).length
    const before = reads()
    await click([...el.querySelectorAll('button')].find((b) => b.textContent === 'Read it again'))
    await settle()
    expect(reads()).toBe(before + 1)
    expect(text()).not.toContain('The config moved while you were editing')
  })

  it('no secret value ever goes through a write', async () => {
    const h = await mountConfig()
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    await click(btn('Apply as v13'))
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Apply as v13'))
    await settle()
    expect(JSON.stringify(writes(h.calls))).not.toContain('sk-live-ABC123')
    expect(JSON.stringify(writes(h.calls))).not.toContain('auth.api_key')
  })
})

describe('Restore in History', () => {
  it('asks first, says what changes and when it applies, then restores expecting the current version', async () => {
    const h = await mountConfig({ config: { ...fixtureConfig, workers: [] } })
    await open('History')
    await settle()
    expect(el.querySelector('[aria-label="v12"] button[aria-label^="Restore"]')).toBeNull()
    const restore = el.querySelector('[aria-label="v1"] button[aria-label="Restore v1"]')
    expect(restore).not.toBeNull()
    await click(restore)
    await settle()
    const dialog = el.querySelector('[role=alertdialog]')
    expect(dialog?.textContent).toContain('Restore v1 in')
    expect(dialog?.textContent).toContain('new version, v13, on top of v12')
    expect(dialog?.textContent).toContain('applies on the next deployment')
    expect(dialog?.textContent).toContain('queue.adapter.config.max_attempts 3 → 5')
    expect(writes(h.calls)).toEqual([])
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Restore v1'))
    await settle()
    expect(writes(h.calls).map((x) => [x.method, String(x.path).replace(/.*environments\/[^/]+/, ''), x.body])).toEqual(
      [['POST', '/config/versions/1/restore', { expected_version: 12 }]],
    )
    expect(text()).toContain('Restored v1 as v13.')
  })

  it('waits while changes are not applied', async () => {
    await mountConfig()
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    await open('History')
    await settle()
    expect((el.querySelector('button[aria-label="Restore v1"]') as HTMLButtonElement).disabled).toBe(true)
    expect(text()).toContain('Restore waits until the changes on Worker config are applied or discarded.')
  })
})

describe('a credential typed into a credential-shaped field', () => {
  const keyed = (value: unknown, draft: unknown) => ({
    ...fixtureConfig,
    draft_changed: false,
    workers: fixtureConfig.workers.map((w) =>
      w.name === 'http'
        ? {
            ...w,
            fields: [{ key: 'auth.api_key', value, draft, source: 'ui', editable: true, applies: 'live' }],
          }
        : w,
    ),
  })
  const LITERAL = 'sk-live-TYPED999'

  it('is a problem that blocks Apply and is never shown in the bar or sent', async () => {
    const h = await mountConfig({ config: keyed('${API_KEY}', '${API_KEY}') })
    await type(field('wc-http-auth_api_key'), LITERAL)
    expect(bar()?.textContent).toContain('1 field to fix')
    expect(text()).toContain('Write it as ${VAR}; the value goes in Secrets & variables.')
    expect(bar()?.textContent).not.toContain(LITERAL)
    expect(bar()?.innerHTML).not.toContain(LITERAL)
    await click(btn('Apply as v13'))
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    expect(JSON.stringify(writes(h.calls))).not.toContain(LITERAL)
  })

  it('a stored literal can still be reset, and Discard clears one left in the shared draft', async () => {
    const h = await mountConfig({ config: keyed('${API_KEY}', 'sk-live-STORED1') })
    expect(el.innerHTML).not.toContain('sk-live-STORED1')
    await click(el.querySelector('[aria-label="Reset auth.api_key"]'))
    await settle()
    expect(writes(h.calls).at(-1)?.body).toEqual({ workers: { http: { 'auth.api_key': null } } })
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    await click(btn('Discard'))
    await settle()
    expect(writes(h.calls).at(-1)?.body).toEqual({ workers: { http: { 'auth.api_key': null } } })
    expect(JSON.stringify(writes(h.calls))).not.toContain('sk-live-STORED1')
  })
})

describe('a refused write', () => {
  const quiet = { ...fixtureConfig, draft_changed: false, workers: [fixtureConfig.workers[1]] }
  const keyOf = (w: Record<string, unknown>) => w.idempotency_key

  it('a 422 then a fixed body asks with a new key', async () => {
    let n = 0
    const h = await mountConfig({
      config: quiet,
      apply: () =>
        ++n === 1
          ? { status: 422, body: { code: 'INVALID', message: 'No.' } }
          : { status: 201, body: { ...configVersions.versions[0], number: 13 } },
    })
    await type(field('wc-queue-adapter_config_max_attempts'), '5')
    const go = async () => {
      await click(btn('Apply as v13'))
      await click([...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Apply as v13'))
      await settle()
    }
    await go()
    await go()
    const applies = writes(h.calls).filter((x) => String(x.path).endsWith('/config/apply'))
    expect(applies).toHaveLength(2)
    expect(keyOf(applies[0])).not.toBe(keyOf(applies[1]))
  })

  it('a failed Reset reads the config again', async () => {
    const h = await mountConfig({
      config: withSecret(),
      draft: () => ({ status: 500, body: { code: 'INTERNAL', message: 'Down.' } }),
    })
    const reads = () =>
      h.calls.filter((c) => c.id === 'iii-cloud::api' && String(c.payload?.path).endsWith('/config')).length
    const before = reads()
    await click(el.querySelector('[aria-label="Reset auth.api_key"]'))
    await settle()
    expect(reads()).toBeGreaterThan(before)
  })
})
