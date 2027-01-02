// The values editor (VALUES-PLAN §3.1): the names a compose file reads, where each value comes from, one Save
// through `values::save`. Typed values stay in the component: never in a payload but the save, storage or the page.
import { act, useState } from 'react'
import { describe, expect, it, vi } from 'vitest'
// The shared cases the worker's Rust parser reads too.
import envCases from '../../../tests/fixtures/env-parse.json'
import { cloudMissing, localMissing, needsYou, valuesLine } from '../findings'
import { rcFixing, TEST_ENV } from '../fixtures/check'
import { devValues, RC_PROD, RC_URL, rcValues, valueItem } from '../fixtures/values'
import { Destinations } from '../SecretEntry'
import type { Status, Values } from '../types'
import {
  isVariableName,
  parseEnv,
  runFiles,
  useValues,
  ValuesDialog,
  ValuesEditor,
  type ValuesEditorProps,
} from '../ValuesEditor'
import { type Call, fakeHost } from './host'
import { btn, byText, click, el, flush, root, text, type, ui, usePage } from './util'

usePage()

type Opts = Partial<Pick<ValuesEditorProps, 'only' | 'narrow' | 'after' | 'from' | 'manifest' | 'paste'>>
/** The status with the values' environment selected (the page drops another environment's answer). */
const selecting = (v: { environment_id: string; environment: string }): Status => ({
  ...rcFixing,
  project: {
    ...rcFixing.project!,
    environment: { ...rcFixing.project!.environment!, id: v.environment_id, name: v.environment },
  },
})
async function editor(values: Values, answers: Parameters<typeof fakeHost>[1] = {}, opts: Opts = {}, given?: Status) {
  const s = given ?? selecting(values)
  const h = fakeHost(s, { 'iii-cloud::values': values, ...answers })
  const onSaved = vi.fn()
  const onClose = vi.fn()
  await act(async () =>
    root.render(
      <ValuesEditor
        host={h.host}
        status={s}
        narrow={opts.narrow ?? false}
        after={opts.after}
        from={opts.from}
        manifest={opts.manifest}
        only={opts.only}
        paste={opts.paste}
        onSaved={onSaved}
        onClose={onClose}
      />,
    ),
  )
  await flush()
  return { ...h, onSaved, onClose }
}

const of = (calls: Call[], id: string) => calls.filter((c) => c.id === id).map((c) => c.payload)
const names = () => [...el.querySelectorAll('.iii-cloud-val-row')].map((r) => r.getAttribute('data-name'))
const rowOf = (name: string) => el.querySelector(`.iii-cloud-val-row[data-name="${name}"]`)
const select = (name: string) => el.querySelector(`select[aria-label="Where ${name} comes from"]`) as HTMLSelectElement
const input = (name: string) => el.querySelector(`[aria-label="Value of ${name}"]`) as HTMLInputElement
async function pick(name: string, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value')?.set?.call(select(name), value)
    select(name).dispatchEvent(new Event('change', { bubbles: true }))
  })
}
async function typeArea(area: Element | null, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(area, value)
    area?.dispatchEvent(new Event('input', { bubbles: true }))
  })
}
/** Open Optional when it is folded, then "Show them". */
const more = async () => {
  if (btn('Show')) await click(btn('Show'))
  await click(byText('button', 'Show them'))
}
const heads = () => [...el.querySelectorAll('.iii-cloud-val-ghead')].map((g) => g.textContent)

describe('parseEnv', () => {
  // The Rust file reader keeps a quote that never closes as plain text (the fixture); a pasted text reads it as
  // unread, with no value, and the keys after it still read.
  const unclosed = (v: string) => v.startsWith('"') || v.startsWith("'")
  it.each(envCases as { text: string; expected: { name: string; value: string }[] }[])(
    'reads the shared case %#',
    ({ text, expected }) => {
      expect(parseEnv(text)).toEqual(
        expected.map((e) => (unclosed(e.value) ? { name: e.name, value: '', unread: true } : e)),
      )
    },
  )

  it('a quote that never closes swallows nothing: the keys after it still read', () => {
    expect(parseEnv('JWT_SECRET="abc\\"\nSTRIPE_KEY=sk_live_123\nSENTRY_DSN="https://x"\nLAST=1')).toEqual([
      { name: 'JWT_SECRET', value: '', unread: true },
      { name: 'STRIPE_KEY', value: 'sk_live_123' },
      { name: 'SENTRY_DSN', value: 'https://x' },
      { name: 'LAST', value: '1' },
    ])
    expect(parseEnv("MOTTO='tis the season\nB=1\nC='x'")).toEqual([
      { name: 'MOTTO', value: '', unread: true },
      { name: 'B', value: '1' },
      { name: 'C', value: 'x' },
    ])
    expect(parseEnv('A="oops\nB=1\nC=2')).toEqual([
      { name: 'A', value: '', unread: true },
      { name: 'B', value: '1' },
      { name: 'C', value: '2' },
    ])
  })

  it('an unread value never lists its body lines as names, and a later NAME=value line does not close it', () => {
    const body =
      'KEY="-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC==\nabc=\n-----END PRIVATE KEY-----\n'
    expect(
      parseEnv(body)
        .map((e) => e.name)
        .filter(isVariableName),
    ).toEqual(['KEY'])
    expect(parseEnv('A="oops\nB=5"')).toEqual([
      { name: 'A', value: '', unread: true },
      { name: 'B', value: '5"' },
    ])
  })

  const pem = '-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC==\nabc=\n-----END PRIVATE KEY-----'
  it('reads a quoted value across lines up to its closing quote (a PEM)', () => {
    expect(parseEnv(`KEY="${pem}"\nNEXT=1\n`)).toEqual([
      { name: 'KEY', value: pem },
      { name: 'NEXT', value: '1' },
    ])
    expect(parseEnv(`KEY='${pem}' # a key\r\nNEXT=1`)).toEqual([
      { name: 'KEY', value: pem },
      { name: 'NEXT', value: '1' },
    ])
  })

  it('a quote never closed is flagged unread, never a truncated value', () => {
    // The lines after the opening one are read as lines (nothing is swallowed), the PEM body included.
    expect(parseEnv(`KEY="${pem}\n`)[0]).toEqual({ name: 'KEY', value: '', unread: true })
    expect(parseEnv("A=1\nQ='\n")).toEqual([
      { name: 'A', value: '1' },
      { name: 'Q', value: '', unread: true },
    ])
  })
})
describe('the groups', () => {
  it('Needed first, then Optional: it opens on what is chosen, and the rest stay empty behind "Show them"', async () => {
    const h = await editor(devValues, {}, { from: 'checkout', manifest: 'api/worker-compose-prod.yaml' })
    expect(of(h.calls, 'iii-cloud::values')).toEqual([{ manifest: 'api/worker-compose-prod.yaml', from: 'checkout' }])
    expect(text()).toContain('Secrets & variables for dev')
    expect(text()).toContain(
      'The check needs 1 of the 4 names api/worker-compose-prod.yaml reads. The other 3 are set or optional.',
    )
    expect(heads()).toEqual(['Needed1the check waits for these', 'Optional2left empty, dev deploys without themHide'])
    // The tabs and "Skip the rest" are gone.
    expect(el.querySelector('[role=tab]')?.textContent).not.toMatch(/Not set|All/)
    expect(btn('Skip the rest')).toBeNull()
    // STRIPE needs a value; SEARCH_WEIGHT_STARS has a preselected file; SENTRY_DSN has none, so it stays empty.
    expect(names()).toEqual(['STRIPE_SECRET_KEY', 'SEARCH_WEIGHT_STARS'])
    expect(text()).toContain('1 more stay empty')
    await more()
    expect(names()).toEqual(['STRIPE_SECRET_KEY', 'SEARCH_WEIGHT_STARS', 'SENTRY_DSN'])
    expect(text()).not.toContain('more stay empty')
    // A set name is not listed: the place's Set table is where it is replaced.
    expect(rowOf('GITHUB_CLIENT_ID')).toBeNull()
    expect(rowOf('STRIPE_SECRET_KEY')?.textContent).toContain('billing reads it')
  })

  it('every name has the Secret | Variable toggle; an address shows Variable selected and Secret inert with its reason', async () => {
    await editor(rcValues)
    const tabs = [...(rowOf('APP_BASE_URL')?.querySelectorAll('[role=tab]') ?? [])]
    expect(tabs.map((t) => t.textContent)).toEqual(['Secret', 'Variable'])
    expect(tabs.map((t) => t.getAttribute('aria-selected'))).toEqual(['false', 'true'])
    await click(tabs[0])
    expect(rowOf('APP_BASE_URL')?.querySelectorAll('[role=tab]')[1]?.getAttribute('aria-selected')).toBe('true')
  })

  it('Optional can be folded and opened with its own button', async () => {
    await editor(devValues)
    expect(names()).toContain('SEARCH_WEIGHT_STARS')
    await click(btn('Hide'))
    expect(names()).toEqual(['STRIPE_SECRET_KEY'])
    await click(btn('Show'))
    expect(names()).toContain('SEARCH_WEIGHT_STARS')
  })

  it('Optional starts folded when nothing in it is chosen', async () => {
    const one = { ...rcValues, items: [valueItem('SESSION_SECRET', { need: 'required' }), valueItem('LOG_LEVEL')] }
    await editor(one)
    expect(names()).toEqual(['SESSION_SECRET'])
    expect(btn('Show')).toBeTruthy()
    expect(text()).not.toContain('more stay empty')
  })

  it('a name the agent asked for is needed, with its reason; a database is never a row', async () => {
    await editor(rcValues)
    expect(names()).toContain('SESSION_SECRET')
    expect(rowOf('SESSION_SECRET')?.textContent).toContain('worker-release-control reads it')
    expect(rowOf('SESSION_SECRET')?.textContent).toContain('Signs the session cookies of the web app.')
    expect(rowOf('DATABASE_URL')).toBeNull()
    expect(text()).not.toContain("It's outside iii cloud")
  })

  it('preselects: the address for APP_BASE_URL, .env.test for GH_*, never .env.production; localhost says so', async () => {
    await editor(rcValues)
    expect(select('APP_BASE_URL').value).toBe('env_url')
    expect(rowOf('APP_BASE_URL')?.textContent).toContain(RC_URL)
    expect(select('GH_ORG').value).toBe('env_file:.env.test')
    expect([...select('GH_ORG').options].map((o) => o.textContent)).toContain('From .env.production')
    await more()
    expect(select('RELEASE_NOTES_URL').value).toBe('typed')
    expect([...select('RELEASE_NOTES_URL').options].map((o) => o.textContent)).toContain(
      'From .env.local (points at localhost)',
    )
    expect([...select('SLACK_CHANNEL').options].map((o) => o.textContent)).toContain('Copy from production')
  })

  it('a secret is typed in a password field, its Multi-line text area masked until Show; Variable shows it', async () => {
    await editor(rcValues)
    expect(input('SESSION_SECRET').type).toBe('password')
    expect(input('SESSION_SECRET').placeholder).toBe('Paste the secret')
    const row = '.iii-cloud-val-row[data-name="SESSION_SECRET"] button'
    await click(byText(row, 'Multi-line'))
    expect(input('SESSION_SECRET').tagName).toBe('TEXTAREA')
    expect(rowOf('SESSION_SECRET')?.textContent).toContain('Multi-line: a key or JSON keeps its line breaks.')
    // Masked by default; Show is the person's, and Hide masks it again.
    expect(input('SESSION_SECRET').hasAttribute('data-masked')).toBe(true)
    expect(byText(row, 'Show')?.getAttribute('aria-pressed')).toBe('false')
    await click(byText(row, 'Show'))
    expect(input('SESSION_SECRET').hasAttribute('data-masked')).toBe(false)
    // In the console's broadcast mode it stays covered.
    expect(input('SESSION_SECRET').hasAttribute('data-broadcast-field')).toBe(true)
    await click(byText(row, 'Hide'))
    expect(input('SESSION_SECRET').hasAttribute('data-masked')).toBe(true)
    await click(byText(row, 'One line'))
    const kind = [...(rowOf('SESSION_SECRET')?.querySelectorAll('[role=tab]') ?? [])]
    await click(kind.find((t) => t.textContent === 'Variable'))
    expect(input('SESSION_SECRET').type).toBe('text')
  })

  it('on a phone the editor says so, with its own short title', async () => {
    ui.narrow = true
    await editor(rcValues, {}, { narrow: true })
    expect(el.querySelector('.iii-cloud-val')?.hasAttribute('data-narrow')).toBe(true)
    expect(text()).toContain('Values for test')
    expect(text()).toContain('The check needs 1 of 22')
    expect(btn('Close')).toBeTruthy()
  })

  it('a long name wraps only after its underscores; the kind toggle is on the name’s line', async () => {
    await editor(rcValues, {}, { narrow: true })
    const key = rowOf('HARNESS_E2E_OIDC_AUDIENCE')?.querySelector('.iii-cloud-val-key')
    expect(key?.textContent).toBe('HARNESS_E2E_OIDC_AUDIENCE')
    expect(key?.innerHTML).toContain('HARNESS_<wbr>E2E_<wbr>OIDC_<wbr>AUDIENCE')
    expect(rowOf('HARNESS_E2E_OIDC_AUDIENCE')?.querySelector('.iii-cloud-val-name')?.textContent).toContain(
      'worker-release-control reads it',
    )
  })

  it('no source in the picker skips a value: Skip lives on the check, not here', async () => {
    await editor(rcValues)
    await more()
    expect(el.textContent).not.toContain('Skip')
    expect(text()).not.toContain('Undo')
  })

  it('a name the agent had filled says so, until the person saves their own', async () => {
    const values: Values = {
      ...rcValues,
      items: [
        valueItem('SESSION_SECRET', { filled_by_agent: 'generate', in_cloud: 'set' }),
        valueItem('STRIPE_KEY', { filled_by_agent: 'placeholder', in_cloud: 'set' }),
        valueItem('LOG_LEVEL'),
      ],
    }
    await editor(values)
    expect(rowOf('SESSION_SECRET')?.textContent).toContain('Generated by your agent')
    expect(rowOf('STRIPE_KEY')?.textContent).toContain('Placeholder from your agent: replace it before real use')
    expect(rowOf('LOG_LEVEL')).toBeNull()
  })
})

describe('an env file that is a pipe (1Password asks the person when it is opened)', () => {
  function Page({ host, status }: Pick<ValuesEditorProps, 'host' | 'status'>) {
    const read = useValues(host, status, {})
    const [open, setOpen] = useState(false)
    if (open) return <ValuesEditor host={host} status={status} narrow={false} read={read} />
    return (
      <button type="button" onClick={() => setOpen(true)}>
        Set values
      </button>
    )
  }
  it('a page that opens leaves it closed; the person who opens the values opens it, once', async () => {
    const s = selecting(rcValues)
    const h = fakeHost(s, {
      'iii-cloud::values': (p: Record<string, unknown>) =>
        p.unasked ? { ...rcValues, unopened: ['.env.local'] } : rcValues,
    })
    const read = () => of(h.calls, 'iii-cloud::values')
    await act(async () => root.render(<Page host={h.host} status={s} />))
    await flush()
    expect(read()).toEqual([{ unasked: true }])
    await click(btn('Set values'))
    await flush()
    expect(read()).toEqual([{ unasked: true }, {}])
    expect(names().length).toBeGreaterThan(0)
  })
  it('the editor by itself is the person', async () => {
    const h = await editor(rcValues)
    expect(of(h.calls, 'iii-cloud::values')).toEqual([{}])
  })
})

describe('Save', () => {
  it('counts what is chosen, says what it is, and nothing is written before Save', async () => {
    const h = await editor(rcValues, {}, { after: 'and check again' })
    // 12 optional names have a preselected source; SESSION_SECRET (needed) has nothing yet.
    expect(btn('Save 12 and check again')).toBeTruthy()
    expect(text()).toContain('12 optional values · nothing is written until you save')
    await type(input('SESSION_SECRET'), 'typed-1')
    await more()
    await pick('LOG_LEVEL', 'leave_empty')
    await pick('SLACK_CHANNEL', 'copy:8d1f4b6a-2c3e-4f5a-9b8c-7d6e5f4a3b2c')
    expect(btn('Save 15 and check again')).toBeTruthy()
    expect(text()).toContain('1 needed and 14 optional values · nothing is written until you save')
    expect(of(h.calls, 'iii-cloud::values::save')).toEqual([])
  })

  it('nothing chosen: Save is off and says so', async () => {
    await editor({ ...rcValues, items: [valueItem('SESSION_SECRET', { need: 'required' })] })
    expect((btn('Save') as HTMLButtonElement).disabled).toBe(true)
    expect(text()).toContain('Nothing chosen yet · nothing is written until you save')
  })

  it('the payload: env_file sends its file and no value; typed sends its value; each source its own shape', async () => {
    const results = (p: Record<string, unknown>) => ({
      environment_id: rcValues.environment_id,
      results: (p.items as { name: string }[]).map((x) => ({ name: x.name, ok: true })),
    })
    const h = await editor(rcValues, { 'iii-cloud::values::save': results })
    await type(input('SESSION_SECRET'), 'typed-1')
    await more()
    await pick('LOG_LEVEL', 'leave_empty')
    await click(btn('Save 14'))
    await flush()
    const [sent] = of(h.calls, 'iii-cloud::values::save') as {
      environment_id: string
      manifest: string
      items: Record<string, unknown>[]
    }[]
    expect(sent.environment_id).toBe(rcValues.environment_id)
    expect(sent.manifest).toBe('api/worker-compose-prod.yaml')
    const by = Object.fromEntries(sent.items.map((x) => [x.name, x]))
    expect(by.APP_BASE_URL).toEqual({ name: 'APP_BASE_URL', from: 'env_url' })
    expect(by.GH_ORG).toEqual({ name: 'GH_ORG', from: 'env_file', type: 'secret', file: '.env.test' })
    expect(by.SESSION_SECRET).toEqual({ name: 'SESSION_SECRET', from: 'typed', type: 'secret', value: 'typed-1' })
    expect(by.LOG_LEVEL).toEqual({ name: 'LOG_LEVEL', from: 'leave_empty' })
    expect(sent.items.filter((x) => x.from === 'env_file').every((x) => !('value' in x))).toBe(true)
    expect(by.DATABASE_URL).toBeUndefined()
    expect(h.onSaved).toHaveBeenCalledTimes(1)
    // Saved: each row says so, its value is gone, and the list is read again.
    expect(rowOf('SESSION_SECRET')?.textContent).toContain('Saved')
    expect(el.innerHTML).not.toContain('typed-1')
    expect(of(h.calls, 'iii-cloud::values')).toHaveLength(2)
  })

  it('per row: a refused one says why in plain words and keeps its choice; no onSaved', async () => {
    const answer = {
      environment_id: rcValues.environment_id,
      results: [
        {
          name: 'SESSION_SECRET',
          ok: false,
          error: {
            code: 'NOT_TRIED',
            message: 'Not sent: iii cloud refused an earlier value for your role, so the rest waited.',
          },
        },
        { name: 'SLACK_CHANNEL', ok: false, error: { code: 'ALREADY_SET', message: 'skipped' } },
      ],
    }
    const only = {
      ...rcValues,
      items: rcValues.items.filter((i) => ['SESSION_SECRET', 'SLACK_CHANNEL'].includes(i.name)),
    }
    const h = await editor(only, { 'iii-cloud::values::save': answer })
    await type(input('SESSION_SECRET'), 'kept-value')
    await more()
    await pick('SLACK_CHANNEL', 'copy:8d1f4b6a-2c3e-4f5a-9b8c-7d6e5f4a3b2c')
    await click(btn('Save 2'))
    await flush()
    expect(rowOf('SESSION_SECRET')?.querySelector('[role=alert]')?.textContent).toBe(
      'Not saved. Not sent: iii cloud refused an earlier value for your role, so the rest waited. It stays chosen for the next Save.',
    )
    expect(rowOf('SLACK_CHANNEL')?.querySelector('[role=alert]')?.textContent).toBe(
      "Not saved. It's already set in test; a copy never replaces a value. It stays chosen for the next Save.",
    )
    expect(input('SESSION_SECRET').value).toBe('kept-value')
    expect(btn('Save 2')).toBeTruthy()
    expect(h.onSaved).not.toHaveBeenCalled()
  })

  it("saved in iii cloud but not in the run's .env (LOCAL_NOT_SAVED): a faint note, not an error", async () => {
    const only = { ...rcValues, items: rcValues.items.filter((i) => i.name === 'SESSION_SECRET') }
    const answer = {
      environment_id: rcValues.environment_id,
      results: [{ name: 'SESSION_SECRET', ok: true, error: { code: 'LOCAL_NOT_SAVED', message: 'tracked' } }],
    }
    const h = await editor(only, { 'iii-cloud::values::save': answer })
    await type(input('SESSION_SECRET'), 'a-value')
    await click(btn('Save 1'))
    await flush()
    expect(rowOf('SESSION_SECRET')?.querySelector('[role=alert]')).toBeNull()
    expect(rowOf('SESSION_SECRET')?.textContent).toContain(
      "Saved in iii cloud. The .env of the local run couldn't be written, so the local run doesn't have it.",
    )
    expect(h.onSaved).toHaveBeenCalledTimes(1)
  })

  it("NOT_SAVED keeps the worker's own words; FILE_CHANGED names the file and the name", async () => {
    const answer = {
      environment_id: rcValues.environment_id,
      results: [
        { name: 'GH_ORG', ok: false, error: { code: 'FILE_CHANGED', message: 'gone' } },
        {
          name: 'SESSION_SECRET',
          ok: false,
          error: { code: 'NOT_SAVED', message: 'iii cloud refused it (VALUE_TOO_LONG).' },
        },
      ],
    }
    const only = { ...rcValues, items: rcValues.items.filter((i) => ['GH_ORG', 'SESSION_SECRET'].includes(i.name)) }
    await editor(only, { 'iii-cloud::values::save': answer })
    await type(input('SESSION_SECRET'), 'x')
    await click(btn('Save 2'))
    await flush()
    expect(rowOf('GH_ORG')?.querySelector('[role=alert]')?.textContent).toBe(
      'Not saved. .env.test no longer has GH_ORG. Pick another source, or add it back to the file. It stays chosen for the next Save.',
    )
    expect(rowOf('SESSION_SECRET')?.querySelector('[role=alert]')?.textContent).toBe(
      'Not saved. iii cloud refused it (VALUE_TOO_LONG). It stays chosen for the next Save.',
    )
  })

  it('a refused call (ENVIRONMENT_CHANGED) shows the error and keeps every choice', async () => {
    const err = Object.assign(new Error('The selected environment changed.'), { code: 'ENVIRONMENT_CHANGED' })
    await editor(rcValues, { 'iii-cloud::values::save': err })
    await type(input('SESSION_SECRET'), 'kept-value')
    await click(btn('Save 13'))
    await flush()
    expect(text()).toContain('Another environment is selected now. Nothing was changed')
    expect(input('SESSION_SECRET').value).toBe('kept-value')
    expect(btn('Save 13')).toBeTruthy()
  })

  it('a typed value never reaches storage, pane state or any other call', async () => {
    // jsdom's storages (Node's own global localStorage shadows them without --localstorage-file).
    const w = (globalThis as { jsdom?: { window: Window } }).jsdom?.window ?? window
    const [localStorage, sessionStorage] = [w.localStorage, w.sessionStorage]
    localStorage.clear()
    sessionStorage.clear()
    const saved = { environment_id: rcValues.environment_id, results: [] }
    const h = await editor(rcValues, { 'iii-cloud::values::save': saved })
    await type(input('SESSION_SECRET'), 'never-stored-9f2')
    expect(localStorage.length).toBe(0)
    expect(sessionStorage.length).toBe(0)
    expect(JSON.stringify(ui.panes)).not.toContain('never-stored-9f2')
    await click(btn('Save 13'))
    await flush()
    expect(h.calls.filter((c) => JSON.stringify(c).includes('never-stored-9f2')).map((c) => c.id)).toEqual([
      'iii-cloud::values::save',
    ])
    expect(localStorage.length + sessionStorage.length).toBe(0)
  })
})

describe('Paste a .env', () => {
  const open = async (opts: Opts = {}) => {
    const h = await editor(rcValues, {}, opts)
    await click(btn('Paste a .env'))
    return h
  }
  // What the step says about the paste: everything under the box (the box holds the pasted text itself).
  const steps = () =>
    [...el.querySelectorAll('.iii-cloud-val-paste > :not(textarea)')].map((n) => n.textContent).join(' ')

  it('is a step: the names the file reads it keeps, the ones it leaves out, then Use these N; Back drops it', async () => {
    const h = await open()
    expect(text()).toContain('Paste a .env')
    await typeArea(
      el.querySelector('.iii-cloud-val-paste textarea'),
      'GH_ORG=iii-hq\nFOO=1\nexport SESSION_SECRET="s3cret"\nBAR=2\nDATABASE_URL=postgres://x\n',
    )
    expect(steps()).toContain('2 names your compose file reads')
    expect(steps()).toContain('3 left out')
    for (const name of ['FOO', 'BAR', 'DATABASE_URL']) expect(steps()).toContain(name)
    expect(steps()).toContain('Nothing is written until you save.')
    // Nothing applies before Use these N.
    await click(btn('Back'))
    expect(input('SESSION_SECRET').value).toBe('')
    expect(of(h.calls, 'iii-cloud::values::save')).toEqual([])
    expect(text()).not.toContain('s3cret')
  })

  it('Use these N fills the list as typed values, and writes nothing', async () => {
    const h = await open()
    await typeArea(
      el.querySelector('.iii-cloud-val-paste textarea'),
      'GH_ORG=iii-hq\nFOO=1\nexport SESSION_SECRET="s3cret"\nDATABASE_URL=postgres://x\n',
    )
    await click(btn('Use these 2'))
    expect(el.querySelector('.iii-cloud-val-paste')).toBeNull()
    expect(select('GH_ORG').value).toBe('typed')
    expect(input('GH_ORG').value).toBe('iii-hq')
    expect(input('SESSION_SECRET').value).toBe('s3cret')
    expect(btn('Save 13')).toBeTruthy()
    expect(text()).not.toContain('postgres://x')
    expect(of(h.calls, 'iii-cloud::values::save')).toEqual([])
  })

  it('a PEM pasted whole fills one row; an unclosed quote is flagged "Multi-line value not read"', async () => {
    await open()
    await typeArea(
      el.querySelector('.iii-cloud-val-paste textarea'),
      'GH_APP_PRIVATE_KEY="-----BEGIN-----\nabc=\n-----END-----"\nGH_ORG="never closed\n',
    )
    expect(steps()).toContain('Multi-line value not read: GH_ORG')
    expect(steps()).toContain('1 name your compose file reads')
    await click(btn('Use these 1'))
    expect(input('GH_APP_PRIVATE_KEY').value).toBe('-----BEGIN-----\nabc=\n-----END-----')
    expect(text()).not.toContain('abc=:')
  })

  it('lists only names shaped like variable names, never the key body', async () => {
    await open()
    await typeArea(
      el.querySelector('.iii-cloud-val-paste textarea'),
      'KEY="-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC==\nabc=\nFOO=1\n',
    )
    expect(steps()).toContain('FOO')
    expect(steps()).not.toContain('MIIEvQ')
    expect(steps()).not.toContain('abc')
  })

  it('opens on the step when asked to (the place’s Paste a .env)', async () => {
    await editor(rcValues, {}, { paste: true })
    expect(el.querySelector('.iii-cloud-val-paste')).not.toBeNull()
    expect(btn('Use these')).toBeTruthy()
    expect((btn('Use these') as HTMLButtonElement).disabled).toBe(true)
  })
})

describe('review fixes', () => {
  const pem = '-----BEGIN KEY-----\nabc\n-----END KEY-----'
  const saveAll = (p: Record<string, unknown>) => ({
    environment_id: rcValues.environment_id,
    results: (p.items as { name: string }[]).map((x) => ({ name: x.name, ok: true })),
  })

  it('flipping the toggle to Variable saves the value as a variable', async () => {
    const h = await editor(
      { ...rcValues, items: [valueItem('SESSION_SECRET', { need: 'required' })] },
      { 'iii-cloud::values::save': saveAll },
    )
    await type(input('SESSION_SECRET'), 'plain')
    const tabs = [...(rowOf('SESSION_SECRET')?.querySelectorAll('[role=tab]') ?? [])]
    await click(tabs.find((t) => t.textContent === 'Variable'))
    await click(btn('Save 1'))
    await flush()
    expect(of(h.calls, 'iii-cloud::values::save')[0]).toMatchObject({
      items: [{ name: 'SESSION_SECRET', from: 'typed', type: 'variable', value: 'plain' }],
    })
  })

  it('a multi-line value pasted in the one-line field moves whole to Multi-line and is saved with its breaks', async () => {
    const h = await editor(
      { ...rcValues, items: [valueItem('SESSION_SECRET', { need: 'required' })] },
      { 'iii-cloud::values::save': saveAll },
    )
    const e = new Event('paste', { bubbles: true, cancelable: true })
    Object.assign(e, { clipboardData: { getData: () => pem } })
    await act(async () => {
      input('SESSION_SECRET').dispatchEvent(e)
    })
    expect(e.defaultPrevented).toBe(true)
    expect(input('SESSION_SECRET').tagName).toBe('TEXTAREA')
    await click(btn('Save 1'))
    await flush()
    expect(of(h.calls, 'iii-cloud::values::save')[0]).toMatchObject({ items: [{ value: pem }] })
  })

  it('"Type a value" on a preselected optional row keeps the row, without "Show them"', async () => {
    await editor(rcValues)
    expect(select('GH_ORG').value).toBe('env_file:.env.test')
    await pick('GH_ORG', 'typed')
    expect(names()).toContain('GH_ORG')
    expect(input('GH_ORG').value).toBe('')
    await type(input('GH_ORG'), 'x')
    await type(input('GH_ORG'), '')
    expect(names()).toContain('GH_ORG')
  })

  it('a paste onto a name already set marks it, opens its group, and the footer counts the replacement', async () => {
    const v = {
      ...rcValues,
      items: [
        valueItem('SESSION_SECRET', { need: 'required' }),
        valueItem('LOG_LEVEL', {
          in_cloud: 'set',
          type: 'variable',
          value: 'info',
          updated_at: new Date().toISOString(),
        }),
        valueItem('OTHER'),
      ],
    }
    const h = await editor(v, { 'iii-cloud::values::save': saveAll })
    // Optional is folded: nothing in it is chosen.
    expect(names()).toEqual(['SESSION_SECRET'])
    await click(btn('Paste a .env'))
    await typeArea(el.querySelector('.iii-cloud-val-paste textarea'), 'LOG_LEVEL=debug\nSESSION_SECRET=s')
    expect(el.querySelector('.iii-cloud-val-kept')?.textContent).toContain('LOG_LEVEL')
    expect(el.querySelector('.iii-cloud-val-kept')?.textContent).toContain('replaces the value set')
    expect(el.querySelector('.iii-cloud-val-kept')?.textContent).not.toMatch(/SESSION_SECRET.*replaces/)
    await click(btn('Use these 2'))
    expect(names()).toEqual(['SESSION_SECRET', 'LOG_LEVEL'])
    expect(text()).toContain(
      '1 needed and 1 optional values · replaces 1 already set · nothing is written until you save',
    )
    await click(btn('Save 2'))
    await flush()
    expect(of(h.calls, 'iii-cloud::values::save')).toHaveLength(1)
  })

  it('a pasted name that cannot be saved is left out with its reason, never kept', async () => {
    const v = {
      ...rcValues,
      items: [
        valueItem('SESSION_SECRET', { need: 'required' }),
        valueItem('BAD_ONE', { need: 'required', invalid_name: 'iii cloud stores upper-case names only.' }),
      ],
    }
    await editor(v)
    await click(btn('Paste a .env'))
    await typeArea(el.querySelector('.iii-cloud-val-paste textarea'), 'SESSION_SECRET=a\nBAD_ONE=b')
    expect(btn('Use these 1')).toBeTruthy()
    const out = [...el.querySelectorAll('.iii-cloud-val-kept')].at(-1)?.textContent ?? ''
    expect(out).toContain('BAD_ONE')
    expect(out).toContain('iii cloud stores upper-case names only.')
    await click(btn('Use these 1'))
    expect(input('BAD_ONE')).toBeNull()
  })

  it('a copy shows neither Secret nor Variable selected, and says how it is copied', async () => {
    await editor(rcValues)
    await more()
    await pick('SLACK_CHANNEL', 'copy:8d1f4b6a-2c3e-4f5a-9b8c-7d6e5f4a3b2c')
    const tabs = [...(rowOf('SLACK_CHANNEL')?.querySelectorAll('[role=tab]') ?? [])]
    expect(tabs.map((t) => t.getAttribute('aria-selected'))).toEqual(['false', 'false'])
  })
})

describe('the dialog', () => {
  it('Cancel asks first while a row holds a typed value, and closes at once without one', async () => {
    const s = selecting(rcValues)
    const h = fakeHost(s, { 'iii-cloud::values': rcValues })
    const onClose = vi.fn()
    await act(async () => root.render(<ValuesDialog host={h.host} status={s} narrow={false} onClose={onClose} />))
    await flush()
    await click(btn('Cancel'))
    expect(onClose).toHaveBeenCalledTimes(1)
    await type(input('SESSION_SECRET'), 's3cret')
    await click(btn('Cancel'))
    expect(onClose).toHaveBeenCalledTimes(1)
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain('Close without saving?')
    await click(btn('Keep editing'))
    expect(input('SESSION_SECRET').value).toBe('s3cret')
    await click(btn('Cancel'))
    await click(btn('Close and discard'))
    expect(onClose).toHaveBeenCalledTimes(2)
  })

  it('the close button of the head is the same as Cancel', async () => {
    const h = await editor(rcValues)
    await click(el.querySelector('button[aria-label="Close"]'))
    expect(h.onClose).toHaveBeenCalledTimes(1)
  })
})

describe('the copy a value also goes to (DJ-09)', () => {
  it("says a saved value also lands in the .env of the agent's copy, with its path", async () => {
    const s = selecting(rcValues)
    const withCopy: Status = {
      ...s,
      project: { ...s.project!, workspace: { mode: 'worktree', path: '~/workspaces/registry-iii-cloud', branch: 'b' } },
    }
    await editor(rcValues, {}, {}, withCopy)
    expect(text()).toContain("also goes to the .env of your agent's copy, ~/workspaces/registry-iii-cloud")
  })
})

describe('Destinations', () => {
  it("an API key points at the environment's config page, not at a variables page", async () => {
    const s = { ...rcFixing, connection: { ...rcFixing.connection, method: 'api_key' as const } }
    await act(async () => root.render(<Destinations status={s} saved={false} />))
    expect(byText('a', "Set it on iii cloud's website too")?.getAttribute('href')).toMatch(/\/test\/config$/)
  })
})

describe('read-only', () => {
  it('an API key: no pickers, the console link and the browser sign-in', async () => {
    const h = await editor({ ...rcValues, save: 'api_key' }, {}, {}, { ...rcFixing })
    expect(text()).toContain(
      "An API key can't write secrets and variables. Set them on iii cloud's website, or sign in with the browser.",
    )
    const link = byText('a', "test's values in iii cloud")
    expect(link?.getAttribute('href')).toMatch(/\/test\/config$/)
    expect(el.querySelector('select, input, textarea')).toBeNull()
    expect(btn('Paste a .env')).toBeNull()
    expect(btn('Save')).toBeNull()
    await click(btn('Sign in with your browser'))
    expect(of(h.calls, 'iii-cloud::connect')).toEqual([{ method: 'browser' }])
    await click(btn('Close'))
    expect(h.onClose).toHaveBeenCalledTimes(1)
  })

  it('production without Owner or Admin: read-only, and says who can change it', async () => {
    await editor({ ...rcValues, environment_id: RC_PROD.id, environment: RC_PROD.name, save: 'role' })
    expect(text()).toContain("Changing production's secrets and variables takes Owner or Admin.")
    expect(text()).toContain('Ask an Owner or Admin.')
    expect(el.querySelector('select, input, textarea')).toBeNull()
    expect(btn('Close')).toBeTruthy()
  })
})

describe('what the dialog does with a name', () => {
  it('P3: a name set in iii cloud that the run lacks says so and is only fixed here; a from_file one says its file; never the database', async () => {
    const v = {
      ...rcValues,
      items: [
        valueItem('SESSION_SECRET', { need: 'required', default: null, in_cloud: 'set', here: 'unset' }),
        valueItem('GH_ORG', { here: 'from_file', here_file: 'api/.env.test' }),
        valueItem('DATABASE_URL', { database: true, in_cloud: 'set', here: 'unset' }),
      ],
    }
    await editor(v)
    // Set in iii cloud but not here: still to do, so it is listed and needed.
    expect(names()).toEqual(['SESSION_SECRET'])
    expect(rowOf('SESSION_SECRET')?.textContent).toContain('Set in iii cloud, missing on this machine')
    expect(rowOf('SESSION_SECRET')?.textContent).toContain('needed for the local run')
    // iii cloud has it: nothing to type or replace from here, only an env file of the folder.
    expect(input('SESSION_SECRET')).toBeNull()
    expect(select('SESSION_SECRET')).toBeNull()
    await more()
    expect(rowOf('GH_ORG')?.textContent).toContain('the local run takes it from api/.env.test')
    expect(rowOf('GH_ORG')?.textContent).not.toContain('needed for the local run')
  })

  it('a name read through the secrets worker says so and is never needed for the local run', async () => {
    const v = {
      ...rcValues,
      items: [
        valueItem('DEEPKEY_SECRET_KEY', {
          need: 'required',
          default: null,
          in_cloud: 'unset',
          here: 'not_needed',
          vault: 'secret://DEEPKEY_SECRET_KEY',
        }),
      ],
    }
    await editor(v)
    expect(names()).toEqual(['DEEPKEY_SECRET_KEY'])
    expect(rowOf('DEEPKEY_SECRET_KEY')?.textContent).toContain(
      'read through the secrets worker (secret://DEEPKEY_SECRET_KEY)',
    )
    expect(rowOf('DEEPKEY_SECRET_KEY')?.textContent).not.toContain('needed for the local run')
  })

  it('a copy says the local run needs the value typed only when the run reads it from its .env', async () => {
    const copy = { source: 'copy', environment_id: RC_PROD.id, environment: RC_PROD.name, preselect: false } as const
    const v = {
      ...rcValues,
      items: [
        valueItem('VAULT_KEY', {
          need: 'required',
          default: null,
          here: 'not_needed',
          vault: 'secret://VAULT_KEY',
          suggestions: [copy],
        }),
        valueItem('RUN_KEY', { need: 'required', default: null, here: 'unset', suggestions: [copy] }),
      ],
    }
    await editor(v)
    await pick('VAULT_KEY', `copy:${RC_PROD.id}`)
    await pick('RUN_KEY', `copy:${RC_PROD.id}`)
    expect(rowOf('VAULT_KEY')?.textContent).not.toContain('the local run needs it typed')
    expect(rowOf('RUN_KEY')?.textContent).toContain('iii cloud only; the local run needs it typed.')
  })

  it('a name iii cloud could not read says so, is not preselected from a file, and writes nothing', async () => {
    const v = {
      ...rcValues,
      items: [
        valueItem('MAYBE_SET', {
          need: 'required',
          default: null,
          in_cloud: 'unknown',
          suggestions: [{ source: 'env_file', file: 'api/.env', preselect: true, local: false }],
        }),
      ],
    }
    const h = await editor(v)
    expect(rowOf('MAYBE_SET')?.textContent).toContain("iii cloud's value could not be read")
    expect(select('MAYBE_SET').value).toBe('typed')
    expect(h.calls.filter((c) => c.id === 'iii-cloud::values::save')).toEqual([])
  })

  it('an `only` list that matches none of the read names shows no names, never the full list', async () => {
    await editor(rcValues, {}, { only: ['LEFT_THE_READ'] })
    expect(names()).toEqual([])
    expect(text()).toContain('Nothing left to set here.')
    expect(text()).not.toContain('reads no names')
  })

  it("a name iii cloud can't store: no source, no field, the reason faint; never saved", async () => {
    const odd = {
      ...rcValues,
      items: [
        valueItem('lower_case', { need: 'required', invalid_name: 'iii cloud stores upper-case names only.' }),
        valueItem('SESSION_SECRET', { need: 'required' }),
      ],
    }
    const h = await editor(odd, { 'iii-cloud::values::save': { environment_id: TEST_ENV.id, results: [] } })
    expect(select('lower_case')).toBeNull()
    expect(input('lower_case')).toBeNull()
    expect(rowOf('lower_case')?.querySelector('.iii-cloud-val-note')?.textContent).toBe(
      'iii cloud stores upper-case names only.',
    )
    await type(input('SESSION_SECRET'), 'x')
    await click(btn('Save 1'))
    expect(of(h.calls, 'iii-cloud::values::save')[0]).toMatchObject({
      items: [{ name: 'SESSION_SECRET', from: 'typed' }],
    })
  })

  it('a value typed in test never follows a switch to production: the field is empty, Save leaves it out', async () => {
    const test = selecting(rcValues)
    const prod = selecting({ environment_id: RC_PROD.id, environment: RC_PROD.name })
    const prodValues = { ...rcValues, environment_id: RC_PROD.id, environment: RC_PROD.name }
    let now: Values = rcValues
    const h = fakeHost(test, {
      'iii-cloud::values': () => now,
      'iii-cloud::values::save': { environment_id: RC_PROD.id, results: [] },
    })
    const show = (s: Status) => act(async () => root.render(<ValuesEditor host={h.host} status={s} narrow={false} />))
    await show(test)
    await flush()
    await type(input('SESSION_SECRET'), 'test-only')
    expect(input('SESSION_SECRET').value).toBe('test-only')
    now = prodValues
    await show(prod)
    await flush()
    expect(input('SESSION_SECRET').value).toBe('')
    await click(btn('Save 12'))
    const sent = of(h.calls, 'iii-cloud::values::save')[0] as { environment_id: string; items: { name: string }[] }
    expect(sent.environment_id).toBe(RC_PROD.id)
    expect(sent.items.map((x) => x.name)).not.toContain('SESSION_SECRET')
    expect(JSON.stringify(h.calls)).not.toContain('test-only')
  })

  it("an answer for another environment than the selected one is dropped: test's names never show under production", async () => {
    await editor(rcValues, {}, {}, selecting({ environment_id: RC_PROD.id, environment: 'production' }))
    expect(names()).toEqual([])
  })

  it('a name the file reads with no answer yet is a row with Type a value', async () => {
    const one = { ...rcValues, items: [valueItem('NEW_ONE', { need: 'required', default: null })] }
    await editor(one)
    expect(select('NEW_ONE').value).toBe('typed')
    expect([...select('NEW_ONE').options].map((o) => o.textContent)).toEqual(['Type a value', 'Leave empty'])
  })
})

describe('one truth for the counts (UX-01)', () => {
  const read = (items: Values['items']): Values => ({ ...rcValues, items })
  const quiet: Status = {
    ...rcFixing,
    secrets: [],
    check: { ...rcFixing.check!, problems: [] },
  }
  const names11 = () =>
    Array.from({ length: 11 }, (_, n) =>
      valueItem(`LOC_${n}`, { need: 'required', default: null, in_cloud: 'set', here: 'unset' }),
    )

  it('needsYou keeps what iii cloud lacks apart from what only this machine lacks', () => {
    const items = [
      valueItem('NEEDS_CLOUD', { need: 'required', default: null }),
      valueItem('ONLY_HERE', { need: 'required', default: null, in_cloud: 'set', here: 'unset' }),
      valueItem('SET_AND_HERE', { need: 'required', default: null, in_cloud: 'set', here: 'set' }),
    ]
    const you = needsYou(quiet, read(items))
    expect(you.cloud).toEqual(['NEEDS_CLOUD'])
    expect(you.local).toEqual(['ONLY_HERE'])
    expect([...you.values].sort()).toEqual(['NEEDS_CLOUD', 'ONLY_HERE'])
    expect(valuesLine(you)).toBe(
      "1 value iii cloud doesn't have yet and 1 name has no value for the run on this machine",
    )
    expect(cloudMissing(3)).toBe("3 values iii cloud doesn't have yet")
    expect(localMissing(2)).toBe('2 names have no value for the run on this machine')
  })

  it('names set in iii cloud and missing here are never counted as iii cloud lacking them', () => {
    const you = needsYou(quiet, read(names11()))
    expect(you.cloud).toEqual([])
    expect(you.local).toHaveLength(11)
    expect(valuesLine(you)).toBe('11 names have no value for the run on this machine')
  })

  it('the dialog counts the rest as set or optional, never "optional" when names are set', async () => {
    const items = [
      valueItem('NEEDS_ONE', { need: 'required', default: null }),
      valueItem('ALREADY_SET', { need: 'required', default: null, in_cloud: 'set', here: 'set' }),
      valueItem('SOMETHING_OPTIONAL'),
    ]
    await editor(read(items))
    expect(text()).toContain('The check needs 1 of the 3 names')
    expect(text()).toContain('The other 2 are set or optional.')
  })

  it('the env files the run reads list each file once', () => {
    expect(runFiles('production')).toEqual(['.env.production', '.env.local', '.env'])
    expect(runFiles('dev')).toEqual(['.env.dev', '.env.production', '.env.local', '.env'])
  })
})

describe('a save that is partly refused (GP-01, GP-05)', () => {
  const some = {
    ...rcValues,
    items: [valueItem('FIRST_ONE', { need: 'required', default: null }), valueItem('SECOND_ONE', { suggestions: [] })],
  }
  const answer = {
    environment_id: rcValues.environment_id,
    results: [
      { name: 'FIRST_ONE', ok: true },
      {
        name: 'SECOND_ONE',
        ok: false,
        error: { code: 'NOT_SAVED', message: 'Value is too long for iii cloud.', status: 422 },
      },
    ],
  }

  it("says '1 saved, 1 not saved', shows the cloud's own sentence and opens the folded group of the failed row", async () => {
    const h = await editor(some, { 'iii-cloud::values::save': answer })
    await type(input('FIRST_ONE'), 'one')
    await more()
    await pick('SECOND_ONE', 'typed')
    await type(input('SECOND_ONE'), 'two')
    // Hide Optional: the failed row must come back open.
    await click(btn('Hide'))
    expect(rowOf('SECOND_ONE')).toBeNull()
    await click(btn('Save 2'))
    await flush()
    expect(text()).toContain('1 saved, 1 not saved')
    expect(rowOf('SECOND_ONE')?.textContent).toContain('Not saved. Value is too long for iii cloud.')
    expect(h.onSaved).not.toHaveBeenCalled()
  })

  it('the dialog tells its owner something changed when it closes, even after a partial save', async () => {
    const s = selecting(some)
    const h = fakeHost(s, { 'iii-cloud::values': some, 'iii-cloud::values::save': answer })
    const onClose = vi.fn()
    const onChanged = vi.fn()
    const onSaved = vi.fn()
    await act(async () =>
      root.render(
        <ValuesDialog
          host={h.host}
          status={s}
          narrow={false}
          onClose={onClose}
          onChanged={onChanged}
          onSaved={onSaved}
        />,
      ),
    )
    await flush()
    await type(input('FIRST_ONE'), 'one')
    await click(btn('Save 1'))
    await flush()
    await click(btn('Cancel'))
    expect(onChanged).toHaveBeenCalledTimes(1)
    expect(onClose).toHaveBeenCalledTimes(1)
  })
})

describe('Paste a .env: what it says (GP-06)', () => {
  const open = async () => {
    await editor(rcValues)
    await click(btn('Paste a .env'))
  }
  const steps = () =>
    [...el.querySelectorAll('.iii-cloud-val-paste > :not(textarea)')].map((n) => n.textContent).join(' ')

  it('says so when no line is NAME=value', async () => {
    await open()
    await typeArea(el.querySelector('.iii-cloud-val-paste textarea'), 'just some words here')
    expect(steps()).toContain('No line looks like NAME=value')
  })

  it('leaves an empty value out, with why, so a set name never becomes an empty Replace', async () => {
    await open()
    await typeArea(el.querySelector('.iii-cloud-val-paste textarea'), 'SESSION_SECRET=\nGH_ORG=iii-hq\n')
    expect(btn('Use these 1')).toBeTruthy()
    expect(steps()).toContain('SESSION_SECRET')
    expect(steps()).toContain('empty, so left as it is')
    await click(btn('Use these 1'))
    expect(input('SESSION_SECRET').value).toBe('')
    expect(input('GH_ORG').value).toBe('iii-hq')
  })

  it('a set name the run here does not read (an env file example, the vault) can be replaced; only a run-read one waits for this machine', async () => {
    const set = { need: 'required', default: null, in_cloud: 'set' } as const
    await editor({
      ...rcValues,
      items: [
        valueItem('EXAMPLE_KEY', { ...set, here: 'not_needed' }),
        valueItem('RUN_KEY', { ...set, here: 'unset' }),
      ],
    })
    await click(btn('Paste a .env'))
    await typeArea(el.querySelector('.iii-cloud-val-paste textarea'), 'EXAMPLE_KEY=new-value-1\nRUN_KEY=new-value-2\n')
    expect(steps()).toContain('RUN_KEY')
    expect(steps()).toContain('set in iii cloud, missing on this machine')
    await click(btn('Use these 1'))
    expect(input('EXAMPLE_KEY').value).toBe('new-value-1')
    expect(rowOf('EXAMPLE_KEY')?.textContent).not.toContain('missing on this machine')
    expect([...select('EXAMPLE_KEY').options].map((o) => o.textContent)).toContain('Replace')
  })

  it('names that are lower case or not read are listed with why, and no line says every name is a secret', async () => {
    await open()
    await typeArea(el.querySelector('.iii-cloud-val-paste textarea'), 'lower_case=1\nNOT_READ_AT_ALL=2\n')
    expect(steps()).toContain('lower_case')
    expect(steps()).toContain('not a name iii cloud takes')
    expect(steps()).toContain('NOT_READ_AT_ALL')
    expect(steps()).toContain('not read by the compose file')
    expect(steps()).not.toContain('Each goes in as a secret')
  })

  it('Back keeps the pasted text', async () => {
    await open()
    await typeArea(el.querySelector('.iii-cloud-val-paste textarea'), 'GH_ORG=iii-hq\n')
    await click(btn('Back'))
    expect(el.querySelector('.iii-cloud-val-paste')).toBeNull()
    await click(btn('Paste a .env'))
    expect((el.querySelector('.iii-cloud-val-paste textarea') as HTMLTextAreaElement).value).toBe('GH_ORG=iii-hq\n')
  })
})
