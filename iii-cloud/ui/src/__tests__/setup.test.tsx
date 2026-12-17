import { describe, expect, it } from 'vitest'
import { boards, cardRecords } from '../fixtures'
import { base } from '../fixtures/base'
import { FILE } from '../fixtures/setup'
import { startStatus } from '../fixtures/start'
import type { Status } from '../types'
import type { Call } from './host'
import { board, btn, click, ctx, el, flush, lastCall, mount, text, type, usePage, where } from './util'

usePage()

const radios = (group: string) => [...el.querySelectorAll(`[role=radiogroup][aria-label="${group}"] [role=radio]`)]
const _radio = (group: string, label: string) => radios(group).find((r) => r.textContent?.startsWith(label))
const _checked = (group: string) =>
  radios(group)
    .find((r) => r.getAttribute('aria-checked') === 'true')
    ?.textContent?.trim()
const of = (h: { calls: Call[] }, id: string) => h.calls.filter((c) => c.id === id).map((c) => c.payload)
/** The page's own calls, without the status and cloud reads. */
const sent = (h: { calls: Call[] }) =>
  h.calls.map((c) => c.id).filter((id) => id !== 'iii-cloud::status' && id !== 'iii-cloud::api')
const path = where
/** The four rows: label to its value (first line) and note. */
const detail = (label: string) => {
  const r = [...el.querySelectorAll('.iii-cloud-detail')].find(
    (x) => x.querySelector('.iii-cloud-detail-label')?.textContent === label,
  )
  return r
    ? {
        value: r.querySelector('.iii-cloud-detail-value')?.firstChild?.textContent,
        note: r.querySelector('.iii-cloud-detail-note')?.textContent,
        change: r.querySelector('button') as HTMLButtonElement,
      }
    : null
}
const _changeOf = (label: string) => detail(label)?.change
const _opened = () =>
  [...el.querySelectorAll('.iii-cloud-detail-open .iii-cloud-setup-label')].map((x) => x.textContent)
/** A status that takes the project up once `project::use` was called, as the worker does. */
const _takesUp = (s: Status, env: { id: string; name: string; production: boolean; branch: string }) => {
  let used = false
  return {
    status: (() =>
      used
        ? {
            ...s,
            project: {
              ...s.project!,
              workspace: { mode: 'worktree' as const, path: '~/workspaces/registry-iii-cloud', branch: 'b' },
              environment: { ...env, manifest: FILE, url: null },
              environments: [env],
            },
          }
        : s) as unknown as Status,
    use: () => {
      used = true
      return {}
    },
  }
}
const _primary = () => el.querySelector('button[data-variant=primary]') as HTMLButtonElement | null

describe('sign in (First1)', () => {
  it('offers the isolated hello-api walkthrough before sign-in, but not during approval or an error', async () => {
    await mount({ ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } })
    const demo = el.querySelector('a.iii-cloud-first-deploy')
    expect(demo?.textContent).toContain('Try a first deploy')
    expect(demo?.textContent).toContain('creates no resources')
    expect(demo?.getAttribute('href')).toBe('https://cloud.iii.dev/sign-in/first-deploy?from=harness')
    expect(demo?.getAttribute('target')).toBe('_blank')

    await board('setup-signin')
    expect(el.querySelector('.iii-cloud-first-deploy')).toBeNull()

    const error = Object.assign(new Error('failed'), { code: 'UNAVAILABLE' })
    await mount(
      { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
      {},
      { 'iii-cloud::connect': error },
    )
    await click(btn('Sign in with your browser'))
    expect(el.querySelector('.iii-cloud-first-deploy')).toBeNull()
  })

  it('an expired code offers a new sign-in with a new code, not the same page again', async () => {
    const s = boards['setup-signin'].status
    const h = await mount(
      {
        ...s,
        connection: {
          ...s.connection,
          device: { ...s.connection.device!, expires_at: new Date(Date.now() - 1000).toISOString() },
        },
      },
      ctx({ at: 'setup' }),
    )
    expect(text()).toContain('This code expired.')
    expect(el.querySelector('a[href="https://cloud.iii.dev/device"]')).toBeNull()
    await click(btn('Get a new code'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::connect', payload: { method: 'browser' } })
  })

  it('waiting: the code, the wait, the page again, one note, the API key under a disclosure; no list of steps, no rail', async () => {
    await board('setup-signin')
    expect(el.querySelector('h2#iii-cloud-signin')?.textContent).toBe('Sign in to iii cloud')
    expect(text()).toContain('type this code there, check the device it names, then approve it.')
    expect(el.querySelector('.iii-cloud-setup-lead')?.textContent).not.toContain('opened')
    expect(text()).toContain('WXYZ-1234')
    expect(text()).toMatch(/Waiting for your approval · the code expires in 9 min/)
    const link = el.querySelector('a[href="https://cloud.iii.dev/device"]')
    expect(link?.getAttribute('target')).toBe('_blank')
    expect(link?.textContent).toBe('Open cloud.iii.dev/device (opens in a new tab)')
    expect(el.innerHTML).not.toMatch(/href="[^"]*WXYZ/)
    expect(text()).toContain(
      'The session stays on this machine. If you ask your agent to help, it deploys with this session but never sees it.',
    )
    expect(text()).toContain('After you approve, this page goes on by itself.')
    expect(text()).not.toMatch(/You step in|Where you step in/)
    expect(el.querySelector('aside')).toBeNull()
    // A waiting sign-in can always be cancelled, on the first run too: it ends in the worker.
    expect(btn('Cancel')).toBeTruthy()
    expect(document.querySelector('.cl-head')).toBeTruthy() // the cloud's header, no second bar
    expect(path()).toBeUndefined()
  })

  it('with projects on this machine, Cancel ends the sign-in and goes back to Projects', async () => {
    const h = await mount(
      { ...startStatus, connection: boards['setup-signin'].status.connection },
      ctx({ at: 'setup' }),
    )
    expect(text()).toContain('WXYZ-1234')
    await click(btn('Cancel'))
    expect(of(h, 'iii-cloud::disconnect')).toEqual([{}])
    expect(path()).toBe('Projects')
  })

  it('on the first run Cancel ends the sign-in and stays on the sign-in', async () => {
    const h = await board('setup-signin')
    await click(btn('Cancel'))
    expect(of(h, 'iii-cloud::disconnect')).toEqual([{}])
    expect(document.querySelector('.cl-head')).toBeTruthy()
    expect(path()).toBeUndefined()
  })

  it('a key iii cloud refuses stays typed: Save works again without typing it twice', async () => {
    const err = Object.assign(new Error('rejected'), { code: 'KEY_REJECTED' })
    const h = await mount(
      { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
      {},
      { 'iii-cloud::connect': err },
    )
    await click(btn("Can't use a browser here? Use an API key"))
    expect(text()).toContain("under your team's API keys")
    expect(text()).toContain('Paste the key first.')
    const key = () => el.querySelector('input[type="password"]') as HTMLInputElement
    await type(key(), 'k-123')
    await click(btn('Save key'))
    expect(key().value).toBe('k-123')
    expect(btn('Save key')?.hasAttribute('disabled')).toBe(false)
    expect(text()).toContain('iii cloud rejected the API key')
    expect(of(h, 'iii-cloud::connect')).toHaveLength(1)
  })

  it('the key goes to the vault with secrets::set, then connect carries only its name', async () => {
    const h = await mount({ ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } })
    expect(text()).not.toContain('Waiting for your approval')
    // The browser button calls connect; the API key waits behind a disclosure, named IIICLOUD_API_KEY.
    await click(btn('Sign in with your browser'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::connect', payload: { method: 'browser' } })
    expect(el.querySelector('#iii-cloud-secret-name')).toBeNull()
    await click(btn("Can't use a browser here? Use an API key"))
    expect((el.querySelector('#iii-cloud-secret-name') as HTMLInputElement).value).toBe('IIICLOUD_API_KEY')
    expect(text()).toContain("It can't create projects or environments, so adding a project needs the browser")
    await type(el.querySelector('input[type="password"]'), 'k-123')
    await click(btn('Save key'))
    expect(sent(h).slice(-2)).toEqual(['secrets::set', 'iii-cloud::connect'])
    expect(lastCall(h.calls)?.payload).toEqual({ method: 'api_key', secret: 'IIICLOUD_API_KEY' })
    expect(h.calls.filter((c) => JSON.stringify(c).includes('k-123')).map((c) => c.id)).toEqual(['secrets::set'])
  })

  it('a secret this save created is deleted when the key is definitively refused; never an existing one, never on a timeout', async () => {
    const cases = [
      [[], 'KEY_REJECTED', 1],
      [[], 'KEY_SIGN_IN_UNAVAILABLE', 1],
      [[{ name: 'IIICLOUD_API_KEY' }], 'KEY_REJECTED', 0],
      [[], 'TIMEOUT', 0],
    ] as const
    for (const [existing, code, deletes] of cases) {
      const refuse = Object.assign(new Error('no'), { code })
      const h = await mount(
        { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
        ctx({ at: 'setup' }),
        { 'secrets::list': { secrets: existing }, 'iii-cloud::connect': refuse },
      )
      await click(btn("Can't use a browser here? Use an API key"))
      await type(el.querySelector('input[type="password"]'), 'k-123')
      await click(btn('Save key'))
      await flush()
      expect(of(h, 'iii-cloud::connect').at(-1)).toEqual({ method: 'api_key', secret: 'IIICLOUD_API_KEY' })
      expect(of(h, 'secrets::delete')).toHaveLength(deletes)
      if (deletes) expect(of(h, 'secrets::delete')[0]).toEqual({ name: 'IIICLOUD_API_KEY' })
    }
  })

  it('KEY_SIGN_IN_UNAVAILABLE: plain words and a browser sign-in, not an error about ids', async () => {
    const err = Object.assign(new Error("This iii cloud can't sign in with an API key yet."), {
      code: 'KEY_SIGN_IN_UNAVAILABLE',
    })
    const h = await mount(
      { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
      ctx({ at: 'setup' }),
      { 'iii-cloud::connect': (p: Record<string, unknown>) => (p.method === 'api_key' ? Promise.reject(err) : {}) },
    )
    await click(btn("Can't use a browser here? Use an API key"))
    await type(el.querySelector('input[type="password"]'), 'k-123')
    await click(btn('Save key'))
    expect(text()).toContain("can't sign in with an API key yet. Sign in with the browser instead.")
    expect(text()).not.toContain('Something went wrong')
    await click(btn('Sign in with your browser'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::connect', payload: { method: 'browser' } })
  })

  it('BROWSER_SIGN_IN_UNAVAILABLE: a warn panel with Try again; the key opens with its name focused', async () => {
    const err = Object.assign(new Error('This iii cloud does not accept worker sign-in yet; use an API key.'), {
      code: 'BROWSER_SIGN_IN_UNAVAILABLE',
    })
    await mount(
      { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
      {},
      { 'iii-cloud::connect': err },
    )
    await click(btn('Sign in with your browser'))
    const panel = el.querySelector('[role=status][data-variant=warn]')?.textContent ?? ''
    expect(panel).toContain("Browser sign-in isn't available on this iii cloud yet")
    expect(panel).toContain('Use an API key below.')
    expect(btn('Sign in with your browser')).toBeNull()
    expect(btn('Try again')?.getAttribute('data-variant')).toBe('secondary')
    expect(document.activeElement?.id).toBe('iii-cloud-secret-name')
  })

  it('a kept SIGN_IN_REQUIRED sends the page to the sign-in only while the connection is not connected', async () => {
    const p = { ...base.check!.problems[0], id: 'sir', code: 'SIGN_IN_REQUIRED', owner: 'person' as const }
    const kept = { ...base, check: { ...base.check!, problems: [p] } }
    // Connected: a record the worker left behind from before the sign-in must not hide the page.
    await mount(kept, ctx({ at: 'setup' }, 2))
    expect(text()).not.toContain('Sign in to iii cloud')
    const h = await mount({ ...kept, connection: { ...cardRecords.signedOut } }, ctx({ at: 'setup' }, 3))
    expect(text()).toContain('Sign in to iii cloud')
    await click(btn('Sign in with your browser'))
    expect(of(h, 'iii-cloud::connect')).toEqual([{ method: 'browser' }])
  })

  it('signed in, the sign-in is never asked again: the confirmation shows at once', async () => {
    await board('setup-existing', ctx({ at: 'setup', step: 'signin' }))
    // Its dev is live: the review opens it.
    expect(text()).toContain('registry is already on iii cloud')
    expect(text()).not.toContain('Sign in to iii cloud')
  })
})
