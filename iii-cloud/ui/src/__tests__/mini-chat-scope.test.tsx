// The mini chat knows where the person is: the place and what is picked in it, shown and sent with what they ask,
// and each page's own (two panes never share a pick). Beside the Check on a desktop it is a column of the page. A
// question never changes anything: the window says so, and the person lets the agent fix, or go on with its fix.
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it } from 'vitest'
import { useChatPick } from '../chatContext'
import { boards } from '../fixtures'
import { agent, signedOut } from '../fixtures/base'
import { passed } from '../fixtures/check'
import { WithMiniChat } from '../MiniChat'
import type { AgentFeed, ChatContext, Problem, Status } from '../types'
import { ui } from './hooks-mock'
import { fakeHost } from './host'
import { btn, click, ctx, el, flush, mount, root, usePage, windowOpen } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const health: Problem = {
  id: 'hello-health',
  source: 'check_here',
  code: 'HEALTHCHECK_MISSING',
  cloud_code: null,
  severity: 'block',
  owner: 'agent',
  title: 'No healthcheck',
  detail: 'Without one, a deploy is Ready even when nothing answers.',
  file: null,
  line: null,
  excerpt: null,
  fix: null,
}
const hello = (over: Partial<Status> = {}): Status => {
  const s = boards['deploy-passed'].status
  return {
    ...s,
    agent: null,
    handoff_brief: null,
    check: { ...passed, id: 'chk-h1', ready: false, deployable: false, problems: [health], run: null },
    ...over,
  }
}
const envOf = (s: Status) => s.project?.environment?.id ?? ''
const feed: AgentFeed = { session_id: 'sess-1', lines: [], asks: [] }
const answers = (more: Record<string, unknown> = {}) => ({
  'iii-cloud::agent::feed': feed,
  'iii-cloud::agent::send': { session_id: 'sess-1' },
  ...more,
})
const about = () => el.querySelector('.iii-cloud-mini-about')?.textContent
const sends = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::agent::send').map((c) => c.payload)

describe('where the person is', () => {
  it('keeps the draft on the page when the session expires and the chat disappears', async () => {
    const status = hello()
    const { host } = fakeHost(status, answers())
    const page = (s: Status) => (
      <WithMiniChat host={host} status={s} go={() => undefined}>
        <input aria-label="Draft" />
      </WithMiniChat>
    )
    await act(async () => root.render(page(status)))
    const draft = el.querySelector<HTMLInputElement>('[aria-label="Draft"]')!
    draft.value = 'unsaved'
    await act(async () => root.render(page({ ...status, connection: signedOut })))
    expect(el.querySelector<HTMLInputElement>('[aria-label="Draft"]')?.value).toBe('unsaved')
    expect(el.querySelector('.iii-cloud-mini')).toBeNull()
  })

  it('on the Check: the picked finding is "this", and the window is a column beside it that the keys resize', async () => {
    const s = hello()
    ui.panes['iii-cloud:mini:open'] = { '': true }
    await mount(s, ctx({ at: 'deploy', env: envOf(s) }), answers())
    await settle()
    delete ui.panes['iii-cloud:mini:open']
    expect(about()).toBe('About Check · No healthcheck')
    const shell = el.querySelector<HTMLElement>('.iii-cloud-shell')
    expect(shell?.hasAttribute('data-dock')).toBe(true)
    const edge = el.querySelector<HTMLElement>('[role=separator][aria-label="Resize your agent\'s chat"]')
    expect(edge?.getAttribute('aria-valuenow')).toBe('380')
    await act(async () => void edge?.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true })))
    expect(edge?.getAttribute('aria-valuenow')).toBe('404')
    expect(shell?.style.getPropertyValue('--iii-cloud-dock')).toBe('404px')
    // A smaller pane caps the dock, then switches to a floating chat. The saved width survives both.
    const resize = async (width: number) => {
      if (!shell) throw new Error('missing shell')
      shell.getBoundingClientRect = () => new DOMRect(0, 0, width, 820)
      await act(async () => void shell.dispatchEvent(new Event('scroll')))
    }
    await resize(1050)
    expect(edge?.getAttribute('aria-valuenow')).toBe('330')
    await resize(990)
    expect(shell?.hasAttribute('data-dock')).toBe(false)
    expect(el.querySelector('.iii-cloud-mini')).toBeTruthy()
    await resize(1440)
    expect(shell?.style.getPropertyValue('--iii-cloud-dock')).toBe('404px')
    // Minimize makes it the pill again, and the page has its whole width back.
    await click(btn('Minimize'))
    expect(shell?.hasAttribute('data-dock')).toBe(false)
  })

  it('another place is not docked, and says only the place', async () => {
    const s = hello()
    ui.panes['iii-cloud:mini:open'] = { '': true }
    await mount(s, ctx({ at: 'secrets', env: envOf(s) }), answers())
    await settle()
    delete ui.panes['iii-cloud:mini:open']
    expect(about()).toBe('About Secrets & variables')
    expect(el.querySelector('.iii-cloud-shell')?.hasAttribute('data-dock')).toBe(false)
  })

  it("each page has its own pick: one pane's selection never reaches another's", async () => {
    const s = hello()
    const host = fakeHost(s, answers()).host
    ui.panes['iii-cloud:mini:open'] = { '': true }
    const Pick = ({ c }: { c: ChatContext }) => {
      useChatPick(c)
      return null
    }
    const panes = [document.createElement('div'), document.createElement('div')]
    const roots = panes.map((p) => {
      p.className = 'iii-cloud-shell'
      document.body.append(p)
      return createRoot(p)
    })
    const page = (c: ChatContext) => (
      <WithMiniChat host={host} status={s} go={() => undefined} route={{ at: 'logs', env: envOf(s) }}>
        <Pick c={c} />
      </WithMiniChat>
    )
    await act(async () => {
      roots[0].render(page({ place: 'logs', worker: 'api', excerpt: ['GET /hello 500'] }))
      roots[1].render(page({ place: 'logs', worker: 'jobs' }))
    })
    await settle()
    delete ui.panes['iii-cloud:mini:open']
    const words = panes.map((p) => p.querySelector('.iii-cloud-mini-about')?.textContent)
    expect(words).toEqual(['About Logs · api · 1 line selected', 'About Logs · jobs'])
    await act(async () => {
      for (const r of roots) r.unmount()
    })
    for (const p of panes) p.remove()
  })
})

describe('a question changes nothing until the person says to fix', () => {
  it('a question journey says so, and "Let it fix this" is the fix of what the person is on', async () => {
    const s = hello({ agent: { ...agent('working'), kind: 'ask', intent: 'ask' } })
    const h = await mount(s, ctx({ at: 'deploy', env: envOf(s) }), answers())
    await settle()
    const win = el.querySelector('.iii-cloud-mini')
    expect(win?.textContent).toContain('Questions only: your agent answers and changes nothing.')
    // No fix steps for a question.
    expect(win?.querySelector('.iii-cloud-steps')).toBeNull()
    await click(btn('Let it fix this'))
    await settle()
    expect(sends(h).at(-1)).toEqual({
      handoff_id: 'ho-1',
      text: 'Fix it.',
      intent: 'fix',
      context: { place: 'check', check_id: 'chk-h1', problem_id: 'hello-health' },
    })
  })

  it('a fix the person paused to ask waits, and "Continue the fix" lets it go on in the same chat', async () => {
    windowOpen('ho-1')
    const s = hello({ agent: { ...agent('working'), kind: 'ready', intent: 'ask' } })
    const h = await mount(s, ctx({ at: 'env', env: envOf(s) }), answers())
    await settle()
    expect(el.querySelector('.iii-cloud-mini')?.textContent).toContain(
      'Its fix waits while you ask: your agent answers and changes nothing.',
    )
    expect(btn('Let it fix this')).toBeNull()
    await click(btn('Continue the fix'))
    await settle()
    expect(sends(h).at(-1)).toEqual({ handoff_id: 'ho-1', intent: 'fix', text: 'Continue the fix.' })
  })

  it('a message for a chat that is not the selected environment any more is refused in plain words', async () => {
    windowOpen('ho-1')
    const s = hello({ agent: agent('working') })
    const wrong = Object.assign(new Error('x'), {
      code: 'WRONG_CHAT',
      message: "This chat is not the selected environment's any more. Look again before you send.",
    })
    await mount(s, ctx({ at: 'env', env: envOf(s) }), answers({ 'iii-cloud::agent::send': wrong }))
    await settle()
    const box = el.querySelector('.iii-cloud-mini textarea') as HTMLTextAreaElement
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(box, 'why?')
      box.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await act(async () => void box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    await settle()
    expect(el.querySelector('.iii-cloud-mini-error')?.textContent).toBe(
      'This chat is for another environment now. Look at the page again before you send.',
    )
  })
})
