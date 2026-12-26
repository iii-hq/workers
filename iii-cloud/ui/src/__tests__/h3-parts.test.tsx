// Round H, stream H3: the shared parts (notice roles, leave guard, stale/reset notices, focus), the hub's read
// timeouts and agent events, sign-in words, add-project words, and the mini chat's unreachable / unsupported states.
import { act, useState } from 'react'
import { describe, expect, it } from 'vitest'
import { agent as agentOf, base, ENV, signedOut } from '../fixtures/base'
import { startStatus } from '../fixtures/start'
import { applyChange, hubOf, useLocked } from '../hub'
import { agoWords, drafts, getSwitchedFrom, roleOf, setSwitchedFrom } from '../model'
import { Notice, ResetNotice, RetryButton, StaleNotice, useLeave, whatGoes } from '../parts'
import type { Status } from '../types'
import { fakeHost } from './host'
import { board, btn, click, ctx, el, flush, mount, root, text, usePage } from './util'

usePage()

const T = (m: number) => new Date(Date.now() - m * 60_000).toISOString()
const SIGN_IN = { code: 'SIGN_IN_REQUIRED', severity: 'block', owner: 'person', title: 'Sign in again' }
const withSignIn = (s: Status): Status =>
  ({ ...s, check: { ...(s.check as NonNullable<Status['check']>), problems: [SIGN_IN] } }) as unknown as Status

describe('Notice announces itself', () => {
  it('alert for the alert variant, status for the rest', async () => {
    await act(async () =>
      root.render(
        <>
          <Notice variant="alert" headline="bad" />
          <Notice variant="warn" headline="careful" />
          <Notice variant="info" headline="fyi" />
        </>,
      ),
    )
    expect([...el.children].map((c) => c.getAttribute('role'))).toEqual(['alert', 'status', 'status'])
  })

  it('moves focus to the place heading when a focused notice goes, from a button that disables itself as the real ones do', async () => {
    const App = ({ on }: { on: boolean }) => {
      const [busy, setBusy] = useState(false)
      return (
        <>
          <h2 tabIndex={-1}>Projects</h2>
          {on ? (
            <Notice
              headline="x"
              action={
                <button type="button" aria-disabled={busy || undefined} onClick={() => setBusy(true)}>
                  Dismiss
                </button>
              }
            />
          ) : null}
        </>
      )
    }
    await act(async () => root.render(<App on />))
    ;(btn('Dismiss') as HTMLElement).focus()
    await click(btn('Dismiss'))
    // It went busy, and kept focus (a `disabled` button would have dropped it to the page).
    expect(document.activeElement?.textContent).toBe('Dismiss')
    await act(async () => root.render(<App on={false} />))
    expect(document.activeElement?.textContent).toBe('Projects')
  })
})

describe('the status read waits 15 s, a refresh 60 s', () => {
  it('passes timeoutMs', async () => {
    const h = await mount(base)
    const calls = () =>
      (h.host.iii.call as unknown as { mock: { calls: unknown[][] } }).mock.calls.filter(
        (c) => c[0] === 'iii-cloud::status',
      )
    expect(calls()[0][2]).toEqual({ timeoutMs: 15_000 })
    await act(async () => hubOf(h.host).refresh(true))
    expect(calls().at(-1)?.[2]).toEqual({ timeoutMs: 60_000 })
  })
})

describe('an agent event of another environment', () => {
  const s = { ...base, agent: agentOf('working') } as Status
  const ev = (environment_id?: string) => ({
    kind: 'agent' as const,
    id: 'ho-2',
    terminal: false,
    summary: '',
    record: { ...agentOf('waiting_for_you'), handoff_id: 'ho-2', environment_id },
  })
  it('is dropped; the selected environment is taken; one without an environment is taken', () => {
    expect(applyChange(s, ev('someone-else')).agent?.handoff_id).toBe('ho-1')
    expect(applyChange(s, ev(ENV.id)).agent?.handoff_id).toBe('ho-2')
    expect(applyChange(s, ev(undefined)).agent?.handoff_id).toBe('ho-2')
  })
})

describe('a kept SIGN_IN_REQUIRED while connected', () => {
  const Probe = ({ status }: { status: Status }) => {
    const h = fakeHost(status)
    return <span>{useLocked(h.host, status) ? 'locked' : 'free'}</span>
  }
  it('locks only a signed-out connection', async () => {
    await act(async () => root.render(<Probe status={withSignIn(base)} />))
    expect(text()).toBe('free')
    await act(async () => root.render(<Probe status={withSignIn({ ...base, connection: signedOut })} />))
    expect(text()).toBe('locked')
  })
  it('does not send the first-run page to sign in', async () => {
    await mount(withSignIn(base), { panelContext: { id: 1, pageId: 'iii-cloud', context: { at: 'setup' } } })
    expect(text()).not.toContain('Sign in to iii cloud')
  })
})

describe('roleOf and agoWords', () => {
  it('has no role in a team the account is not in', () => {
    const s = { ...base, project: { ...base.project, team: { id: 'other', name: 'o', slug: 'o' } } } as Status
    expect(roleOf(s)).toBeNull()
    expect(roleOf(base)).toBeTruthy()
  })
  it('says how long ago, then the date', () => {
    const now = Date.parse('2026-12-09T12:00:00Z')
    expect(agoWords('2026-12-09T11:59:40Z', now)).toBe('just now')
    expect(agoWords('2026-12-09T11:48:00Z', now)).toBe('12 min ago')
    expect(agoWords('2026-12-09T10:00:00Z', now)).toBe('2 h ago')
    expect(agoWords('2026-12-07T10:00:00Z', now)).toBe('7 Dec')
  })
})

describe('the leave guard', () => {
  const calls: string[] = []
  const Probe = ({ status }: { status: Status }) => {
    const h = fakeHost(status)
    const { leave, dialog } = useLeave(h.host, status)
    return (
      <>
        <button type="button" onClick={() => leave('Sign out', () => calls.push('out'), true)}>
          so
        </button>
        <button type="button" onClick={() => leave('Switch account', () => calls.push('switch'), true)}>
          sw
        </button>
        <button type="button" onClick={() => leave('billing', () => calls.push('open'))}>
          op
        </button>
        {dialog}
      </>
    )
  }
  const settle = () => act(async () => void (await new Promise((r) => setTimeout(r, 80))))
  const idle = { ...base, agent: null, secrets: [], deploys: [] } as Status

  it('sign out asks even when idle and says what really happens; first focus stays on the dialog own Stay', async () => {
    calls.length = 0
    await act(async () => root.render(<Probe status={idle} />))
    await click(btn('so'))
    await settle()
    expect(text()).toContain('Sign out of iii cloud?')
    expect(text()).toContain('stop reaching iii cloud')
    expect(text()).toContain('Deployments already in iii cloud go on')
    expect(document.activeElement?.textContent).not.toBe('Sign out')
    expect(calls).toEqual([])
    await click(btn('Sign out'))
    expect(calls).toEqual(['out'])
  })

  it('switch account asks with its own title, naming the account', async () => {
    calls.length = 0
    setSwitchedFrom(null)
    await act(async () => root.render(<Probe status={idle} />))
    await click(btn('sw'))
    expect(text()).toContain('Switch account?')
    expect(text()).toContain('You are signed in as')
    expect(text()).toContain('stop reaching iii cloud')
    expect(text()).toContain('Your agent acts as the new account')
    expect(text()).toContain('cancel the new sign-in, you stay signed out')
    await click(btn('Switch account'))
    expect(calls).toEqual(['switch'])
    expect(getSwitchedFrom()).toBeTruthy()
    setSwitchedFrom(null)
  })

  it('opening another project asks only with a typed value', async () => {
    calls.length = 0
    const waiting = { ...idle, agent: agentOf('waiting_for_you') } as Status
    await act(async () => root.render(<Probe status={waiting} />))
    await click(btn('op'))
    expect(calls).toEqual(['open'])
    const me = Symbol('draft')
    drafts.add(me)
    try {
      await click(btn('op'))
      expect(text()).toContain('What you typed is not saved')
      expect(calls).toEqual(['open'])
    } finally {
      drafts.delete(me)
    }
  })

  it('"at work" only while the agent is working', () => {
    expect(whatGoes({ ...idle, agent: agentOf('waiting_for_you') } as Status)).toEqual([])
    expect(whatGoes({ ...idle, agent: agentOf('working') } as Status)).toEqual(['your agent is at work'])
  })
})

describe('stale and reset notices', () => {
  it('a retry shows it is on it', async () => {
    let done!: () => void
    await act(async () =>
      root.render(<RetryButton label="Try again" onRetry={() => new Promise<void>((r) => (done = r))} />),
    )
    await click(btn('Try again'))
    expect(el.querySelector('button')?.getAttribute('aria-busy')).toBe('true')
    await act(async () => done())
    expect(el.querySelector('button')?.getAttribute('aria-busy')).toBeNull()
  })

  it('the reset notice names what is gone, when, and the next step; the not-kept form has its own headline', async () => {
    const reset = { at: T(5), sections: ['connection', 'checks'], file: '/home/ana/.iii/state.json.bad' }
    await act(async () => root.render(<ResetNotice host={fakeHost(base).host} status={{ ...base, reset }} />))
    expect(text()).toContain('your sign-in and saved checks')
    expect(text()).toContain('~/.iii/state.json.bad')
    expect(text()).toContain('Sign in again if it asks')
    await act(async () =>
      root.render(<ResetNotice host={fakeHost(base).host} status={{ ...base, reset: { ...reset, file: '' } }} />),
    )
    expect(text()).toContain("couldn't be read or set aside")
  })

  it("Home's stale notice has its own detail", async () => {
    const h = fakeHost(() => {
      throw new Error('down')
    })
    // The hub is stale once a read failed.
    await act(async () => void hubOf(h.host).refresh(false))
    await flush()
    await act(async () => root.render(<StaleNotice host={h.host} status={base} home />))
    expect(text()).toContain('Opening another project waits until it answers. This page keeps trying.')
    expect(text()).not.toContain('greyed out')
  })
})

describe('sign-in words', () => {
  it('device: type the code, check the device, approve it; the wait is one text run; the agent words', async () => {
    const h = await board('setup-signin')
    expect(text()).toContain('type this code there, check the device it names, then approve it')
    expect(text()).toContain('If you ask your agent to help, it deploys with this session but never sees it.')
    expect(el.querySelector('.iii-cloud-device-wait')?.textContent).toBe(
      'Waiting for your approval · the code expires in 9 min',
    )
    expect(text()).toContain('After you approve')
    expect(h.calls.length).toBeGreaterThan(0)
  })

  it('first-run lead names GitHub; the key help starts for a project already on iii cloud and links the cloud', async () => {
    await mount({ ...base, connection: signedOut, project: null } as Status)
    expect(text()).toContain('The same page creates one.')
    await click(btn("Can't use a browser here? Use an API key"))
    expect(text()).toContain('For a project already on iii cloud')
    expect(text()).toContain("this machine's secrets")
    const link = [...el.querySelectorAll('a')].find((a) => a.textContent?.startsWith("iii cloud's website"))
    expect(link?.getAttribute('href')).toBe(signedOut.cloud_url)
    expect(link?.className).toContain('iii-cloud-link')
    expect(text()).toContain('so adding a project needs the browser at least once')
  })

  it('an expired code hides the lead, the code and "After you approve"', async () => {
    const waiting = {
      ...signedOut,
      status: 'waiting' as const,
      device: { user_code: 'WXYZ-1234', verification_uri: 'https://cloud.iii.dev/device', expires_at: T(1) },
    }
    await mount({ ...base, connection: waiting, project: null } as Status)
    expect(text()).toContain('This code expired')
    expect(text()).not.toContain('WXYZ-1234')
    expect(text()).not.toContain('type this code')
    expect(text()).not.toContain('After you approve')
  })

  it('a Switch account sign-in says who it was and that cancelling leaves you signed out', async () => {
    // The real flow: Switch account on Home, confirmed; the worker signs out, then starts the browser sign-in.
    const waiting = {
      ...signedOut,
      status: 'waiting' as const,
      device: { user_code: 'WXYZ-1234', verification_uri: 'https://cloud.iii.dev/device', expires_at: T(-9) },
    }
    let s: Status = startStatus
    await mount(() => s, ctx({ at: 'start', tab: 'account' }), {
      'iii-cloud::disconnect': () => ({}),
      'iii-cloud::connect': () => {
        s = { ...s, connection: waiting }
        return {}
      },
    })
    await click(btn('Switch account'))
    await click(
      [...document.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === 'Switch account'),
    )
    await flush()
    await flush()
    expect(text()).toMatch(/You were signed in as \S+@\S+; cancelling leaves you signed out\./)
    expect(text()).not.toContain('ana@example.com')
    setSwitchedFrom(null)
  })
})
