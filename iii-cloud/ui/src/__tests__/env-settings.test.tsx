// Secrets & variables (Ov20–Ov22): every name the compose file reads, once, in three groups (needs a value, set,
// optional); a row's one action; what is saved where; the restart notice only when a value reached iii cloud after
// the serving deployment started.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { apiPath, request } from '../fixtures/base'
import { DEV, devSecretValues, devVariables, boards as settingsBoards, settingsStatus } from '../fixtures/settings'
import { when } from '../model'
import type { Status, Values } from '../types'
import type { Call } from './host'
import {
  board,
  btn,
  byText,
  click,
  cloudAnswers,
  ctx,
  el,
  flush,
  mount,
  place,
  text,
  type,
  ui,
  usePage,
  where,
} from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const writes = (calls: Call[]) => calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload)
const of = (h: { calls: Call[] }, id: string) => h.calls.filter((c) => c.id === id).map((c) => c.payload)
const ok = (body: unknown = {}) => ({ status: 200, body })
const card = (title: string) => el.querySelector(`[aria-label="${title}"]`)
const rows = () => [...el.querySelectorAll('[aria-label="Names"] tbody tr')]
const rowOf = (name: string) => rows().find((r) => r.querySelector('td')?.textContent === name)
/** The optional fold of the names panel. */
const fold = () => el.querySelector('.iii-cloud-set-fold') as HTMLButtonElement
const optionalCells = () => el.querySelectorAll('.iii-cloud-set-optional .iii-cloud-set-cell')
const cells = (name: string) => [...(rowOf(name)?.querySelectorAll('td') ?? [])].map((td) => td.textContent)
/** The row's one action button (Set, Replace or Edit), in whichever group the name is. */
const action = (name: string) => el.querySelector(`button[aria-label$=" ${name}"]`)
const saveInAdd = () => [...el.querySelectorAll('.iii-cloud-set-add button')].find((b) => b.textContent === 'Save')
const path = where
const area = () => el.querySelector('[role=dialog] textarea') as HTMLTextAreaElement
async function typeArea(value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(area(), value)
    area().dispatchEvent(new Event('input', { bubbles: true }))
  })
}
const open = (
  over: Partial<Status> = {},
  values: Values = devSecretValues,
  extra: Record<string, unknown> = {},
  answers = {},
) =>
  mount({ ...settingsStatus, ...over }, ctx({ at: 'secrets', env: DEV.id }), {
    ...cloudAnswers({ [apiPath('/variables', DEV.id)]: devVariables, ...extra }),
    'iii-cloud::values': values,
    ...answers,
  })
const never = () => new Promise(() => undefined)

describe('the three groups', () => {
  it('needs a value, set and optional: each name once, with its counts', async () => {
    await board('secrets-place')
    await settle()
    expect(el.querySelector('.iii-cloud-set-bar')?.textContent).toContain('All17Secrets15Variables2')
    expect(card('Needs a value')?.textContent).toContain('SESSION_SECRET')
    expect(card('Needs a value')?.textContent).toContain('read by registry · no default in your compose file')
    expect(card('Needs a value')?.textContent).toContain("read by registry · can be this environment's address")
    // The screen's one primary is Add name; the editor is a secondary.
    expect(btn('Add name')?.getAttribute('data-variant')).toBe('primary')
    expect(btn('Set 2 values')?.getAttribute('data-variant')).toBe('secondary')
    expect(rows().map((r) => r.querySelector('td')?.textContent)).toEqual([
      'GH_APP_PRIVATE_KEY',
      'GITHUB_CLIENT_SECRET',
      'GITHUB_CLIENT_ID',
      'SEARCH_WEIGHT_STARS',
    ])
    // Optional names fold into one row of the table, closed until the person opens it.
    expect(fold().textContent).toContain('Optional · not set11')
    expect(optionalCells()).toHaveLength(0)
    await click(fold())
    expect(el.querySelector('.iii-cloud-set-optional')?.textContent).toContain(
      'Your compose file gives each an empty default: dev deploys without them',
    )
    expect(optionalCells()).toHaveLength(11)
    expect(path()).toBe('Home / registry · dev / Secrets & variables')
    expect(place()).toBe('Secrets & variables')
  })

  it('the table: name with its kind icon, value, read by, when it applies, updated; needs rows have no Applies', async () => {
    await board('secrets-place')
    await settle()
    const icon = (n: string) => rowOf(n)?.querySelector('svg')?.getAttribute('aria-label')
    expect(icon('GH_APP_PRIVATE_KEY')).toBe('Secret')
    expect(icon('GITHUB_CLIENT_ID')).toBe('Variable')
    expect(cells('GH_APP_PRIVATE_KEY')[2]).toBe('registry')
    expect(cells('GH_APP_PRIVATE_KEY')[3]).toBe('after a restart of app')
    expect(cells('GITHUB_CLIENT_SECRET')[3]).toBe('live')
    expect(cells('SEARCH_WEIGHT_STARS')[3]).toBe('at the next deploy')
    expect(
      [...(card('Needs a value')?.querySelectorAll('.iii-cloud-set-need') ?? [])].map((r) => r.textContent).join(),
    ).not.toMatch(/live|next deploy|restart/)
    expect(el.querySelector('thead')?.textContent).toBe('NameValueRead byAppliesUpdated')
  })

  it('a set secret says stored, never its value; a variable shows its value', async () => {
    await board('secrets-place')
    await settle()
    expect(cells('GH_APP_PRIVATE_KEY')[1]).toBe('•••••••• storedReplace')
    expect(cells('GITHUB_CLIENT_ID')[1]).toBe('Iv1.8a61f9b3a7aba766Edit')
    expect(cells('SEARCH_WEIGHT_STARS')[1]).toBe('0.35Edit')
    expect(cells('GH_APP_PRIVATE_KEY')[4]).not.toBe('—')
  })

  it('Find and the kind tabs narrow every group; Group by Worker puts a heading over each worker', async () => {
    await board('secrets-place')
    await settle()
    await type(el.querySelector('.iii-cloud-body input[type=search]'), 'github')
    expect(rows().map((r) => r.querySelector('td')?.textContent)).toEqual(['GITHUB_CLIENT_SECRET', 'GITHUB_CLIENT_ID'])
    expect(card('Needs a value')).toBeNull()
    await click(byText('.cl-ftab', 'Variables2'))
    expect(rows().map((r) => r.querySelector('td')?.textContent)).toEqual(['GITHUB_CLIENT_ID'])
    await click(byText('.cl-ftab', 'All17'))
    await click(byText('.iii-cloud-set-groupby button', 'Worker'))
    expect(rows()[0]?.textContent).toBe('registry')
    await type(el.querySelector('.iii-cloud-body input[type=search]'), 'zzz')
    expect(text()).toContain('No name has “zzz” in it.')
  })

  it('the head has Paste a .env and the one primary, Add name; the tabs are Names and History with their counts', async () => {
    await board('secrets-place')
    await settle()
    expect(btn('Paste a .env')?.getAttribute('data-variant')).toBe('secondary')
    expect(btn('Add name')?.getAttribute('data-variant')).toBe('primary')
    expect(btn('Add a name')).toBeNull()
    const tabs = [...el.querySelectorAll('[aria-label="Secrets & variables views"] [role=tab]')].map(
      (t) => t.textContent,
    )
    expect(tabs).toEqual(['Names17', expect.stringMatching(/^Worker config/), expect.stringMatching(/^History\d+$/)])
  })

  it('the file reads names, and what is set shows in one line under the title', async () => {
    await board('secrets-place')
    await settle()
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('worker-compose.yaml reads 18 names in dev')
    expect(el.querySelector('.cl-pagehead-text > :first-child')?.textContent).toBe('registry · dev')
  })

  it('optional is closed in the table; Set opens the name in place', async () => {
    await board('secrets-allset')
    await settle()
    expect(optionalCells()).toHaveLength(0)
    await click(fold())
    expect(optionalCells()).toHaveLength(11)
    await click(fold())
    expect(optionalCells()).toHaveLength(0)
  })

  it('nothing needs a value: one quiet row, and no card that waits', async () => {
    await board('secrets-allset')
    await settle()
    expect(text()).toContain('Nothing needs a value')
    expect(text()).toContain('dev deploys with what is set')
    expect(card('Needs a value')).toBeNull()
    expect(btn('Set 2 values')).toBeNull()
  })

  it('a name the agent asked for that no file or variable lists is a row too', async () => {
    const ask = { ...request('NEW_TOKEN', 'ask', 'waiting', 'Used by the new worker.'), environment_id: DEV.id }
    await open({ secrets: [ask] })
    await settle()
    expect(card('Needs a value')?.textContent).toContain('Asked by your agent: Used by the new worker.')
    expect(card('Needs a value')?.querySelector('input[type="password"]')).not.toBeNull()
  })

  it("iii cloud's own names are one line, the database named apart from the ones set at each deploy", async () => {
    await board('secrets-place')
    await settle()
    expect(text()).toContain(
      'Set by iii cloud, nothing to do: DATABASE_PRIMARY_URL (the database it made) and at each deploy IIICLOUD_URL, IIICLOUD_ENVIRONMENT and 4 more.',
    )
    expect(action('DATABASE_PRIMARY_URL')).toBeNull()
    expect(action('IIICLOUD_URL')).toBeNull()
  })

  it('the foot is one line, and says what a worker needs cannot be deleted', async () => {
    await board('secrets-place')
    await settle()
    expect(text()).toContain('Secret values are never shown, here or in iii cloud.')
    expect(text()).toContain("A name a worker reads can't be deleted: registry reads GH_APP_PRIVATE_KEY.")
    expect(text()).not.toContain('This is the only place that lists every name')
  })

  it('configuration history is the History tab: what runs now and its link to iii cloud', async () => {
    await board('secrets-place')
    await settle()
    expect(card('Configuration history')).toBeNull()
    await click([...el.querySelectorAll('[role=tab]')].find((t) => t.textContent?.startsWith('History')))
    const history = card('Configuration history')
    expect(history?.textContent).toContain('v7 is in dev · applied')
    expect(history?.textContent).toContain('by you')
    expect(history?.querySelector('a')?.textContent).toContain('In iii cloud')
    expect(history?.querySelector('.iii-cloud-vrow')).not.toBeNull()
  })

  it('reads only the variables, the names and the history: nothing else', async () => {
    const h = await board('manage-settings')
    await settle()
    for (const gone of [
      'Use my app file',
      'What the next deploy runs',
      "Workers' config",
      'Rotate credentials',
      'Restart the engine',
    ]) {
      expect(text()).not.toContain(gone)
    }
    const reads = h.calls.filter((c) => c.id === 'iii-cloud::api').map((c) => String(c.payload?.path))
    expect(reads).toContain(apiPath('/variables', DEV.id))
    expect(
      // `/config` is read once for the Worker config tab's count.
      reads.filter(
        (p) =>
          (/resources|config(?!\/versions$)|machines|domains/.test(p) && !p.endsWith('/config')) || p.endsWith(DEV.id),
      ),
    ).toEqual([])
  })
})

describe('the states', () => {
  it('loading: no counts, four quiet rows', async () => {
    await open({}, devSecretValues, {}, { 'iii-cloud::values': never, 'iii-cloud::api': never })
    await settle()
    expect(el.querySelectorAll('.iii-cloud-set-srow')).toHaveLength(4)
    expect(el.querySelector('.iii-cloud-set-bar')).toBeNull()
    expect(text()).not.toContain('need a value')
    expect(text()).not.toContain('reads 0 names')
  })

  it('nothing declared: an empty state with Paste a .env and Add a name', async () => {
    await board('secrets-empty')
    await settle()
    expect(text()).toContain('No secrets or variables in dev')
    expect(el.querySelectorAll('[data-empty] button')).toHaveLength(2)
    expect(text()).toContain('reads no names')
  })

  it('only built-ins: the file reads no names', async () => {
    const builtin = {
      name: 'IIICLOUD_GIT_BRANCH',
      type: 'builtin',
      value: null,
      status: 'set',
      required_by: [],
      applies: null,
      updated_at: null,
    }
    await open({}, { ...devSecretValues, items: [] }, { [apiPath('/variables', DEV.id)]: { variables: [builtin] } })
    await settle()
    expect(text()).toContain('No secrets or variables in dev')
    expect(text()).toContain('reads no names')
    expect(text()).not.toContain('reads 0 names')
  })

  it("a name iii cloud wants that the next deploy's compose file no longer reads is not listed", async () => {
    const stale = {
      ...devVariables.variables[0],
      name: 'OLD_DB_URL',
      status: 'missing',
      required_by: ['app'],
      updated_at: null,
    }
    await open({}, devSecretValues, {
      [apiPath('/variables', DEV.id)]: { variables: [...devVariables.variables, stale] },
    })
    await settle()
    expect(text()).not.toContain('OLD_DB_URL')
    expect(text()).toContain('Nothing needs a value')
  })

  it("iii cloud didn't answer: one panel with Retry, and the names as chips with no state", async () => {
    const h = await board('secrets-unanswered')
    await settle()
    expect(text()).toContain("Couldn't read dev's secrets and variables from iii cloud")
    expect(card('Names your compose file reads')?.textContent).toContain('and 12 more')
    expect(card('Names your compose file reads')?.textContent).toContain('SESSION_SECRET')
    expect(text()).not.toContain('Needs a value')
    expect(text()).not.toContain('Takes effect')
    const before = h.calls.filter((c) => c.id === 'iii-cloud::api').length
    await click(btn('Retry'))
    await settle()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::api').length).toBeGreaterThan(before)
  })

  it('a value iii cloud could not give (its list failed): never the empty state', async () => {
    const down = () => {
      throw new Error('down')
    }
    await open(
      { variables: [], secrets: [] },
      devSecretValues,
      {},
      { 'iii-cloud::values': down, 'iii-cloud::api': down },
    )
    await settle()
    expect(text()).toContain("Couldn't read")
    expect(text()).not.toContain('No secrets or variables in')
  })

  it('Paste a .env is off while there is no list of names to read', async () => {
    await open(
      {},
      devSecretValues,
      {},
      {
        'iii-cloud::values': () => {
          throw new Error('down')
        },
      },
    )
    await settle()
    expect((btn('Paste a .env') as HTMLButtonElement).disabled).toBe(true)
  })
})

describe('the restart notice', () => {
  it('shows when a value reached iii cloud after the serving deployment started, with its two actions', async () => {
    // `when` is a clock time only on the same day as now: pin now to the change, so midnight cannot move it.
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(Date.parse(devVariables.variables[0].updated_at as string))
    const h = await board('manage-settings')
    await settle()
    const headline = `STRIPE_SECRET_KEY changed at ${when(devVariables.variables[0].updated_at as string)}`
    vi.useRealTimers()
    const note = byText('[role=status] b', headline)
    expect(note).not.toBeUndefined()
    expect(note?.parentElement?.textContent).toContain(
      'The app and jobs groups keep the old value until they restart. The next deploy restarts them too.',
    )
    expect(btn('Restart app and jobs now')).not.toBeNull()
    expect(btn('Wait for the next deploy')).not.toBeNull()
    // Wait for the next deploy hides it without a call.
    await click(btn('Wait for the next deploy'))
    expect(text()).not.toContain('keep the old value')
    expect(writes(h.calls)).toEqual([])
  })

  it('Restart app and jobs now asks, then restarts each group as the person', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::api::write': () => ok() })
    await settle()
    await click(btn('Restart app and jobs now'))
    expect(writes(h.calls)).toEqual([])
    await click(el.querySelector('[role=alertdialog] button'))
    await settle()
    expect(writes(h.calls).map((w) => [w?.method, w?.path])).toEqual([
      ['POST', apiPath('/machines/groups/app/restart', DEV.id)],
      ['POST', apiPath('/machines/groups/jobs/restart', DEV.id)],
    ])
    expect(text()).not.toContain('keep the old value')
  })

  it('not at all when nothing changed since the deployment started, or the value is live', async () => {
    const old = {
      variables: devVariables.variables.map((v) => ({ ...v, updated_at: v.updated_at && '2020-01-01T00:00:00Z' })),
    }
    await open({}, devSecretValues, { [apiPath('/variables', DEV.id)]: old })
    await settle()
    expect(text()).not.toContain('changed at')
    const live = { variables: devVariables.variables.map((v) => ({ ...v, applies: 'live' })) }
    await mount({ ...settingsStatus }, ctx({ at: 'secrets', env: DEV.id }, 2), {
      ...cloudAnswers({ [apiPath('/variables', DEV.id)]: live }),
      'iii-cloud::values': devSecretValues,
    })
    await settle()
    expect(text()).not.toContain('changed at')
  })
})

describe('saving from a row', () => {
  it('Replace on a secret: the value goes only to secret::provide, never another call', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::secret::provide': { id: 'sr-1', state: 'set' } })
    await settle()
    await click(action('STRIPE_SECRET_KEY'))
    const input = el.querySelector('input[type="password"]')
    expect(input).not.toBeNull()
    const value = 'sk_live_9f8e7d6c5b4a'
    await type(input, value)
    await click(btn('Save'))
    await settle()
    // The page makes the request itself: the agent's `secret` (which refuses names the file no longer reads) is never called.
    expect(of(h, 'iii-cloud::secret')).toEqual([])
    expect(of(h, 'iii-cloud::secret::provide')).toEqual([
      { name: 'STRIPE_SECRET_KEY', description: 'Read by billing.', value, environment_id: DEV.id },
    ])
    expect(JSON.stringify(h.calls.filter((c) => !c.id.startsWith('iii-cloud::secret')))).not.toContain(value)
  })

  it('Edit on a variable: PUT with the new value; Save waits for a change', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::api::write': () => ok() })
    await settle()
    await click(action('SEARCH_WEIGHT_STARS'))
    expect((btn('Save') as HTMLButtonElement).disabled).toBe(true)
    await type(el.querySelector('tbody input'), '0.5')
    await click(btn('Save'))
    await settle()
    expect(writes(h.calls)).toEqual([
      {
        method: 'PUT',
        path: apiPath('/variables/SEARCH_WEIGHT_STARS', DEV.id),
        body: { type: 'variable', value: '0.5' },
        idempotency_key: expect.any(String),
      },
    ])
  })

  it('the kind is chosen where the value is typed: Secret | Variable on the open row, no menu', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::api::write': () => ok() })
    await settle()
    expect(rowOf('STRIPE_SECRET_KEY')?.querySelectorAll('button')).toHaveLength(2)
    await click(action('STRIPE_SECRET_KEY'))
    // A secret opens as a secret: a password field, and the chooser on it.
    expect(el.querySelector('tbody input[type="password"]')).not.toBeNull()
    await click(byText('tbody button', 'Variable'))
    expect(text()).toContain('Not secret: everyone on the team can read a variable')
    await type(el.querySelector('tbody input[type="text"], tbody input:not([type])'), 'plain')
    await click(btn('Save'))
    await settle()
    expect(writes(h.calls)[0]).toMatchObject({ body: { type: 'variable', value: 'plain' } })
    // A variable opens as a variable; the chooser turns it into a secret.
    await click(action('SEARCH_WEIGHT_STARS'))
    await click(byText('tbody button', 'Secret'))
    expect(el.querySelector('tbody input[type="password"]')).not.toBeNull()
  })

  it("an agent's ask for the name is the one the value answers", async () => {
    const ask = { ...request('ASSET_BUCKET_KEY', 'ask', 'waiting', 'Where uploads go.'), environment_id: DEV.id }
    const h = await open({ secrets: [ask] }, devSecretValues, {}, { 'iii-cloud::secret::provide': { state: 'set' } })
    await settle()
    await click(fold())
    await click(action('ASSET_BUCKET_KEY'))
    await type(el.querySelector('input[type="password"]'), 'bucket-1')
    await click(btn('Save'))
    await settle()
    expect(of(h, 'iii-cloud::secret')).toEqual([])
    expect(of(h, 'iii-cloud::secret::provide')).toEqual([{ request_id: ask.id, value: 'bucket-1' }])
  })

  it('Delete asks first, and a name a worker needs cannot be deleted', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::api::write': () => ok() })
    await settle()
    await click(action('GITHUB_CLIENT_ID'))
    await click(btn('Delete'))
    expect(writes(h.calls)).toEqual([])
    await click(el.querySelector('[role=alertdialog] button'))
    await settle()
    expect(writes(h.calls)[0]).toMatchObject({
      method: 'DELETE',
      path: apiPath('/variables/GITHUB_CLIENT_ID', DEV.id),
      query: { confirm: 'GITHUB_CLIENT_ID' },
    })
    await click(action('STRIPE_SECRET_KEY'))
    expect((btn('Delete') as HTMLButtonElement).disabled).toBe(true)
    expect(text()).toContain("billing reads it, so it can't be deleted")
  })

  it("the cloud's refusal is shown as it says it", async () => {
    const forbidden = {
      status: 403,
      body: { code: 'FORBIDDEN', message: 'Only an Owner or Admin can change variables.' },
    }
    await board('manage-settings', {}, { 'iii-cloud::api::write': () => forbidden })
    await settle()
    await click(action('SEARCH_WEIGHT_STARS'))
    await type(el.querySelector('tbody input'), '1')
    await click(btn('Save'))
    await settle()
    expect(text()).toContain('Only an Owner or Admin can change variables.')
  })
})

describe('a refused secret', () => {
  it('keeps the typed value and says why unless the answer is set', async () => {
    const waiting = { state: 'waiting', error: { code: 'NEEDS_BROWSER_SIGN_IN', message: 'x' } }
    const h = await board(
      'manage-settings',
      {},
      { 'iii-cloud::secret': { id: 'sr-1' }, 'iii-cloud::secret::provide': waiting },
    )
    await settle()
    await click(action('STRIPE_SECRET_KEY'))
    await type(el.querySelector('input[type="password"]'), 'sk_live_9f8e7d6c')
    await click(btn('Save'))
    await settle()
    expect(of(h, 'iii-cloud::secret::provide')).toHaveLength(1)
    expect((el.querySelector('input[type="password"]') as HTMLInputElement).value).toBe('sk_live_9f8e7d6c')
    expect(text()).toContain('Not saved')
    expect(text()).not.toContain('Saved. It went to')
  })

  it('a pasted value with line breaks moves whole to the Multi-line field', async () => {
    await board('manage-settings', {}, { 'iii-cloud::secret': { id: 'sr-1' } })
    await settle()
    await click(action('STRIPE_SECRET_KEY'))
    const input = el.querySelector('input[type="password"]') as HTMLInputElement
    const pem = '-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBg=\n-----END PRIVATE KEY-----\n'
    const e = new Event('paste', { bubbles: true, cancelable: true })
    Object.assign(e, { clipboardData: { getData: () => pem } })
    await act(async () => {
      input.dispatchEvent(e)
    })
    expect(e.defaultPrevented).toBe(true)
    expect((el.querySelector('textarea') as HTMLTextAreaElement).value).toBe(pem)
    expect(text()).toContain('That value has line breaks')
  })

  it('saved in iii cloud but the .env failed: says saved, gives the .env reason, clears the value', async () => {
    await board(
      'manage-settings',
      {},
      {
        'iii-cloud::secret': { id: 'sr-1' },
        'iii-cloud::secret::provide': {
          state: 'failed',
          cloud: 'set',
          local: null,
          error: { code: 'ENV_WRITE_FAILED', message: 'x' },
        },
      },
    )
    await settle()
    await click(action('STRIPE_SECRET_KEY'))
    await type(el.querySelector('input[type="password"]'), 'sk_live_9f8e7d6c')
    await click(btn('Save'))
    await settle()
    expect(text()).toContain('Saved. It went to iii cloud')
    expect(text()).toContain('Not written to the .env')
    expect(text()).not.toContain('Not saved')
    // The form closes; what it said stays in the place's one status line.
    expect(el.querySelector('input[type="password"]')).toBeNull()
    expect([...el.querySelectorAll('[role=status]')].at(-1)?.textContent).toContain('Not written to the .env')
  })

  it('says plainly when a multi-line value went to iii cloud only, and hides the value again', async () => {
    await board(
      'manage-settings',
      {},
      {
        'iii-cloud::secret': { id: 'sr-1' },
        'iii-cloud::secret::provide': { state: 'set', cloud: 'set', local: 'skipped' },
      },
    )
    await settle()
    await click(action('STRIPE_SECRET_KEY'))
    await click(btn('Show value'))
    await click(btn('Multi-line'))
    await act(async () => {
      const ta = el.querySelector('textarea') as HTMLTextAreaElement
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(ta, 'a\nb')
      ta.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await click(btn('Save'))
    await settle()
    expect(text()).toContain('Saved. It went to iii cloud for registry · dev only, not to the .env')
    expect(btn('Show value')).toBeNull()
    expect([...el.querySelectorAll('[role=status]')].at(-1)?.textContent).toContain(
      'Saved. It went to iii cloud for registry · dev only',
    )
  })

  it('a multi-line secret has a masked text area and a Show value toggle', async () => {
    await board('manage-settings', {}, { 'iii-cloud::secret': { id: 'sr-1' } })
    await settle()
    await click(action('STRIPE_SECRET_KEY'))
    await click(btn('Multi-line'))
    const area = el.querySelector('textarea') as HTMLTextAreaElement
    expect(area.hasAttribute('data-masked')).toBe(true)
    await click(btn('Show value'))
    expect(btn('Show value')?.getAttribute('aria-pressed')).toBe('true')
    expect(area.hasAttribute('data-masked')).toBe(false)
  })
})

describe('Add', () => {
  it('a secret first: the name is constrained, the value goes only to secret::provide', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::secret::provide': { id: 'sr-add', state: 'set' } })
    await settle()
    await click(btn('Add name'))
    await type(el.querySelector('.iii-cloud-set-add input'), 'new token-1')
    // Nothing is stripped: the rule and the rejected characters are said under the field, and no value field opens.
    expect(el.querySelector('.iii-cloud-set-add [role=alert]')?.textContent).toContain('Not allowed in a name: “ ” “-”')
    expect(el.querySelector('.iii-cloud-set-add input[type="password"]')).toBeNull()
    await type(el.querySelector('.iii-cloud-set-add input'), '1pass')
    expect(el.querySelector('.iii-cloud-set-add [role=alert]')?.textContent).toContain("can't start with a digit")
    await type(el.querySelector('.iii-cloud-set-add input'), 'new_token1')
    const value = 'tok_9f8e7d6c5b4a'
    await type(el.querySelector('.iii-cloud-set-add input[type="password"]'), value)
    await click(saveInAdd())
    await settle()
    expect(of(h, 'iii-cloud::secret')).toEqual([])
    expect(of(h, 'iii-cloud::secret::provide')).toEqual([
      { name: 'NEW_TOKEN1', description: 'Added on the Secrets & variables page.', value, environment_id: DEV.id },
    ])
  })

  it('a variable is written with PUT', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::api::write': () => ok() })
    await settle()
    await click(btn('Add name'))
    const inputs = () => el.querySelectorAll('.iii-cloud-set-add input')
    await type(inputs()[0], 'LOG_LEVEL')
    await click(btn('Variable'))
    await type(inputs()[1], 'debug')
    await click(saveInAdd())
    await settle()
    expect(writes(h.calls)).toEqual([
      {
        method: 'PUT',
        path: apiPath('/variables/LOG_LEVEL', DEV.id),
        body: { type: 'variable', value: 'debug' },
        idempotency_key: expect.any(String),
      },
    ])
  })
})

describe('the unsaved bar', () => {
  it('values typed and not saved sit in one bar: count, names, Discard and Save N values; Discard drops them', async () => {
    await board('secrets-place')
    await settle()
    expect(el.querySelector('.iii-cloud-set-unsaved')).toBeNull()
    await type(el.querySelector('#need-SESSION_SECRET'), 'sk_1')
    await type(el.querySelector('#need-APP_BASE_URL'), 'x_2')
    const bar = el.querySelector('.iii-cloud-set-unsaved')
    expect(bar?.textContent).toContain('2 values not saved')
    expect(bar?.textContent).toContain('SESSION_SECRET')
    expect(btn('Save 2 values')?.getAttribute('data-variant')).toBe('primary')
    // The Secrets tab says it too, in amber.
    expect(el.querySelector('.cl-tabs [role=tab][aria-selected=true]')?.textContent).toContain('2 unsaved')
    await click(btn('Discard'))
    expect(el.querySelector('.iii-cloud-set-unsaved')).toBeNull()
    expect((el.querySelector('#need-SESSION_SECRET') as HTMLInputElement).value).toBe('')
  })

  it('a secret goes through secret::provide, a variable with PUT; one refused stays typed and says why', async () => {
    const h = await board(
      'secrets-place',
      {},
      {
        'iii-cloud::api::write': () => ok(),
        'iii-cloud::secret::provide': { state: 'failed', error: { code: 'X', message: 'iii cloud refused it' } },
      },
    )
    await settle()
    await type(el.querySelector('#need-SESSION_SECRET'), 'sk_1')
    await click(btn('Save 1 value'))
    await settle()
    expect(of(h, 'iii-cloud::secret::provide')[0]).toMatchObject({ name: 'SESSION_SECRET', value: 'sk_1' })
    expect(writes(h.calls)).toEqual([])
    expect(text()).toContain('Not saved')
    expect(text()).toContain('SESSION_SECRET')
    expect(el.querySelector('.iii-cloud-set-unsaved')?.textContent).toContain('1 value not saved')
  })

  it('the secret field has the eye toggle while typing; a variable needs no mask', async () => {
    await board('secrets-place')
    await settle()
    const field = () => el.querySelector('#need-SESSION_SECRET') as HTMLInputElement
    expect(field().type).toBe('password')
    await click(byText('.iii-cloud-set-need button', 'Show value'))
    expect(field().type).toBe('text')
    await click(byText('.iii-cloud-set-need button', 'Variable'))
    expect(field().type).not.toBe('password')
  })
})

describe('a row save and the dialog', () => {
  it('a secret saved on a row refreshes what the dialog reads, closes the form and keeps the note', async () => {
    let saved = false
    const base = settingsBoards['secrets-place'].values as Values
    const after = {
      ...base,
      items: base.items.map((i) => (i.name === 'SESSION_SECRET' ? { ...i, in_cloud: 'set' as const } : i)),
    }
    const h = await board(
      'secrets-place',
      {},
      {
        'iii-cloud::values': () => (saved ? after : base),
        'iii-cloud::secret': { id: 'sr-1' },
        'iii-cloud::secret::provide': () => {
          saved = true
          return { state: 'set' }
        },
      },
    )
    await settle()
    // Typed in place on the name that needs it; saved from the bar, through the secret path only.
    await type(el.querySelector('#need-SESSION_SECRET'), 'sk_1')
    await click(btn('Save 1 value'))
    await settle()
    expect(el.querySelector('.iii-cloud-set-unsaved')).toBeNull()
    expect(card('Needs a value')?.textContent).not.toContain('SESSION_SECRET')
    expect([...el.querySelectorAll('[role=status]')].at(-1)?.textContent).toContain('1 value saved.')
    expect(of(h, 'iii-cloud::values').length).toBeGreaterThan(1)
    await click(btn('Set 1 value'))
    const names = [...el.querySelectorAll('[role=dialog] .iii-cloud-val-row')].map((r) => r.getAttribute('data-name'))
    expect(names).not.toContain('SESSION_SECRET')
  })

  it('"Set N values" counts every name that needs one, not the ones Find shows', async () => {
    await board('secrets-place')
    await settle()
    await type(el.querySelector('.iii-cloud-body input[type=search]'), 'SESSION')
    expect(btn('Set 2 values')).not.toBeNull()
  })
})

describe('Paste a .env and Set values from the place', () => {
  const pasted = [
    '# a comment',
    'SESSION_SECRET=s3cr3t',
    'POSTHOG_API_KEY="phc_1"',
    'DATABASE_PRIMARY_URL=postgres://x',
    'NODE_ENV=production',
  ].join('\n')
  const saved = (names: string[]) => ({
    'iii-cloud::values::save': { environment_id: DEV.id, results: names.map((name) => ({ name, ok: true })) },
  })

  it('Paste a .env is a step: it lists what it keeps and what it leaves out, and nothing is written', async () => {
    const h = await board('secrets-place', {}, saved([]))
    await settle()
    await click(btn('Paste a .env'))
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('Paste a .env')
    await typeArea(pasted)
    const d = el.querySelector('[role=dialog]')?.textContent ?? ''
    expect(d).toContain('2 names your compose file reads')
    expect(d).toContain('SESSION_SECRET')
    expect(d).toContain('POSTHOG_API_KEY')
    // The database is iii cloud's, and NODE_ENV is not read: both left out, never kept.
    expect(d).toContain('2 left out')
    expect(d).toContain('not read by the compose file')
    expect(d).toContain('NODE_ENV')
    expect(d).toContain('DATABASE_PRIMARY_URL')
    expect(btn('Use these 2')).not.toBeNull()
    expect(btn('Back')).not.toBeNull()
    expect(of(h, 'iii-cloud::values::save')).toEqual([])
  })

  it('Use these N fills the list; the save counts what is chosen and sends the pasted values once', async () => {
    const h = await board('secrets-place', {}, saved(['SESSION_SECRET', 'POSTHOG_API_KEY', 'APP_BASE_URL']))
    await settle()
    await click(btn('Paste a .env'))
    await typeArea(pasted)
    await click(btn('Use these 2'))
    expect(of(h, 'iii-cloud::values::save')).toEqual([])
    const d = () => el.querySelector('[role=dialog]')?.textContent ?? ''
    // SESSION_SECRET is needed, POSTHOG_API_KEY optional, APP_BASE_URL takes its preselected address.
    expect(d()).toContain('2 needed and 1 optional values · nothing is written until you save')
    expect(btn('Save 3')).not.toBeNull()
    await click(btn('Save 3'))
    await settle()
    expect(of(h, 'iii-cloud::values::save')).toEqual([
      {
        environment_id: DEV.id,
        manifest: 'worker-compose.yaml',
        items: [
          { name: 'SESSION_SECRET', from: 'typed', type: 'secret', value: 's3cr3t' },
          { name: 'APP_BASE_URL', from: 'env_url' },
          { name: 'POSTHOG_API_KEY', from: 'typed', type: 'secret', value: 'phc_1' },
        ],
      },
    ])
    expect(el.querySelector('[role=dialog]')).toBeNull()
    expect(text()).not.toContain('s3cr3t')
  })

  it('Back returns to the list without applying anything', async () => {
    await board('secrets-place')
    await settle()
    await click(btn('Paste a .env'))
    await typeArea(pasted)
    await click(btn('Back'))
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('Needed')
    expect((el.querySelector('[role=dialog] [aria-label="Value of SESSION_SECRET"]') as HTMLInputElement).value).toBe(
      '',
    )
  })

  it('Set N values opens the editor on the names that need one, Optional folded', async () => {
    const h = await board('secrets-place')
    await settle()
    await click(btn('Set 2 values'))
    const d = el.querySelector('[role=dialog]')?.textContent ?? ''
    expect(d).toContain('Secrets & variables for dev')
    expect(d).toContain('The check needs 2 of the 18 names')
    expect(d).toContain('Needed')
    expect(d).toContain('SESSION_SECRET')
    expect(d).toContain('Optional')
    expect(of(h, 'iii-cloud::values::save')).toEqual([])
  })
})

describe('a key that cannot write, or a role that cannot', () => {
  it('an API key: the list is read-only and points at iii cloud', async () => {
    await board(
      'secrets-place',
      {},
      { 'iii-cloud::values': { ...settingsBoards['secrets-place'].values, save: 'api_key' } },
    )
    await settle()
    expect(text()).toContain("An API key can't write secrets and variables.")
    expect((action('GH_APP_PRIVATE_KEY') as HTMLButtonElement).disabled).toBe(true)
    expect((btn('Add name') as HTMLButtonElement).disabled).toBe(true)
    expect((btn('Paste a .env') as HTMLButtonElement).disabled).toBe(true)
    expect((btn('Set 2 values') as HTMLButtonElement).disabled).toBe(true)
  })

  it('production without Owner or Admin says so', async () => {
    await open({}, { ...devSecretValues, save: 'role' })
    await settle()
    expect(text()).toContain("Changing production's secrets and variables takes Owner or Admin.")
  })
})

describe('on a narrow pane', () => {
  it('the groups are stacked; each name is a row that opens its own form', async () => {
    ui.narrow = true
    await board('secrets-place')
    await settle()
    expect(card('Needs a value')?.textContent).toContain('read by registry · no default in your compose file')
    expect(btn('Add name')?.getAttribute('data-variant')).toBe('primary')
    const row = el.querySelector('button.iii-cloud-set-prow[aria-label="Replace GH_APP_PRIVATE_KEY"]')
    expect(row?.textContent).toContain('Secret · set')
    expect(row?.textContent).toContain('after a restart of app')
    await click(row)
    expect(el.querySelector('input[type="password"]')).not.toBeNull()
    expect(btn('Delete')).not.toBeNull()
  })
})

describe('Add keeps what was typed (GP-03) and offers an outside database (UX-03)', () => {
  const inputs = () => el.querySelectorAll('.iii-cloud-set-add input')

  it('the value survives a name edit and a switch to Variable and back', async () => {
    await board('manage-settings', {}, { 'iii-cloud::secret::provide': { id: 'sr-add', state: 'set' } })
    await settle()
    await click(btn('Add name'))
    await type(inputs()[0], 'MY_TOKEN')
    await type(el.querySelector('.iii-cloud-set-add input[type="password"]'), 'typed-value-1')
    await type(inputs()[0], 'MY_TOKEN_2')
    expect((el.querySelector('.iii-cloud-set-add input[type="password"]') as HTMLInputElement).value).toBe(
      'typed-value-1',
    )
    await click(btn('Variable'))
    expect((inputs()[1] as HTMLInputElement).value).toBe('typed-value-1')
    await click(btn('Secret'))
    expect((el.querySelector('.iii-cloud-set-add input[type="password"]') as HTMLInputElement).value).toBe(
      'typed-value-1',
    )
  })

  it('closing the form with a typed value asks before it drops it', async () => {
    await board('manage-settings')
    await settle()
    await click(btn('Add name'))
    await type(inputs()[0], 'MY_TOKEN')
    await type(el.querySelector('.iii-cloud-set-add input[type="password"]'), 'typed-value-1')
    await click(btn('Close'))
    expect(document.body.textContent).toContain('Discard what you typed?')
  })

  it('opening another row keeps the draft of the first', async () => {
    await board('manage-settings')
    await settle()
    await click(action('STRIPE_SECRET_KEY'))
    await type(el.querySelector('input[type="password"]'), 'half-typed')
    await click(action('SEARCH_WEIGHT_STARS'))
    await click(action('STRIPE_SECRET_KEY'))
    expect((el.querySelector('input[type="password"]') as HTMLInputElement).value).toBe('half-typed')
  })

  it('a database-shaped name offers "my own database" and sends it as external', async () => {
    const h = await board('manage-settings', {}, { 'iii-cloud::secret::provide': { id: 'sr-db', state: 'set' } })
    await settle()
    await click(btn('Add name'))
    await type(inputs()[0], 'DATABASE_URL')
    expect(text()).toContain('This is my own database (outside iii cloud)')
    await type(el.querySelector('.iii-cloud-set-add input[type="password"]'), 'postgres://mine/app')
    await click(saveInAdd())
    await settle()
    expect(of(h, 'iii-cloud::secret::provide')).toEqual([
      {
        name: 'DATABASE_URL',
        description: 'Added on the Secrets & variables page.',
        value: 'postgres://mine/app',
        environment_id: DEV.id,
        external: true,
      },
    ])
  })
})
