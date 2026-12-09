// Round H, fix pass 2 (P2): agent events reach Home's board, the leave guard's kinds and words, role and team words,
// a failed connect's error, and the sign-in screen's clean-up.
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { agent as agentOf, base, signedOut } from '../fixtures/base'
import { agentRun, quiet } from '../fixtures/home-h2'
import { applyChange } from '../hub'
import { getSwitchedFrom, roleLabel, setSwitchedFrom, whoLine } from '../model'
import { useLeave } from '../parts'
import type { AgentRun, ChangeEvent, Status } from '../types'
import { fakeHost } from './host'
import { btn, click, cloudAnswers, ctx, el, flush, mount, root, text, usePage } from './util'

usePage()

const event = (record: AgentRun, terminal = false) =>
  ({ kind: 'agent', id: record.handoff_id, terminal, summary: '', record }) as ChangeEvent

describe('an agent event on the Home board', () => {
  it('upserts into agents by hand-off, keeping the path and project, and drops a stopped one', () => {
    const s = quiet({ agents: [agentRun('working')] })
    const asks = { ...agentOf('waiting_for_you'), handoff_id: 'ho-b', environment_id: 'e-billing-dev' } as AgentRun
    const next = applyChange(s, event(asks))
    expect(next.agents).toHaveLength(1)
    expect(next.agents?.[0]).toMatchObject({ state: 'waiting_for_you', cloud_project_id: 'p-billing' })
    expect(next.agents?.[0].path).toBe(agentRun('working').path)
    // Another environment's event still lands on the board, and is not the selected agent.
    expect(next.agent).toBeNull()
    expect(applyChange(next, event({ ...asks, state: 'stopped' }, true)).agents).toEqual([])
  })

  it('an event turning working into waiting_for_you shows "Your agent asks"', async () => {
    const h = await mount(quiet({ agents: [agentRun('working')] }), ctx({ at: 'start' }), cloudAnswers({}))
    for (let i = 0; i < 5; i++) await flush()
    expect(text()).not.toContain('Your agent asks')
    const asks = agentRun('waiting_for_you', { question: 'Which region?', question_source: 'agent' })
    await act(async () => h.handlers.get('iii::iii-cloud-ui::events::console-test')?.(event(asks)))
    await flush()
    expect(text()).toContain('Your agent asks: Which region?')
  })
})

describe('roleLabel and whoLine', () => {
  it('capitalises a role as iii cloud sends it; nothing gives nothing', () => {
    expect(roleLabel('owner')).toBe('Owner')
    expect(roleLabel('admin')).toBe('Admin')
    expect(roleLabel('')).toBe('')
    expect(roleLabel(null)).toBe('')
    expect(roleLabel(undefined)).toBe('')
  })

  it('names a team only from the connection: a project of a team the account is not in names none', () => {
    const outside = { ...base, project: { ...base.project, team: { id: 'other', name: 'Strangers', slug: 's' } } }
    expect(whoLine(outside as Status)).not.toContain('Strangers')
    expect(whoLine(outside as Status)).not.toContain('team')
    expect(whoLine(base)).toContain('team ')
  })
})

describe('the leave guard: browser sign-in', () => {
  const calls: string[] = []
  const Probe = ({ status }: { status: Status }) => {
    const h = fakeHost(status)
    const { leave, dialog } = useLeave(h.host, status)
    return (
      <>
        <button
          type="button"
          onClick={() => leave('Sign in with your browser', () => calls.push('browser'), 'browser')}
        >
          br
        </button>
        {dialog}
      </>
    )
  }
  const idle = { ...base, agent: null, secrets: [], deploys: [] } as Status
  const settle = () => act(async () => void (await new Promise((r) => setTimeout(r, 80))))

  it('asks with its own title and words, names no sign-out; the words stay while it closes', async () => {
    calls.length = 0
    await act(async () => root.render(<Probe status={idle} />))
    await click(btn('br'))
    await settle()
    const dialog = () => document.querySelector('[role="alertdialog"]')?.textContent ?? ''
    expect(dialog()).toContain('Sign in with your browser?')
    expect(dialog()).not.toContain('Sign out of iii cloud?')
    expect(dialog()).toContain('stop reaching iii cloud')
    // Focus is the dialog's own first one, never the confirm.
    expect(document.activeElement?.textContent).not.toBe('Sign in with your browser')
    // Stay: the title does not turn into another question while the dialog closes.
    await act(async () => (document.querySelector('[role="alertdialog"]') as HTMLElement).focus())
    await click(btn('Stay'))
    expect(document.body.textContent).not.toContain('Leave')
    expect(calls).toEqual([])
    await click(btn('br'))
    await click(btn('Sign in with your browser'))
    expect(calls).toEqual(['browser'])
  })
})

describe('the sign-in screen', () => {
  it('a failed connect shows its error under the button', async () => {
    const err = Object.assign(new Error('boom'), { code: 'CLOUD_UNREACHABLE' })
    await mount({ ...base, connection: signedOut, project: null } as Status, {}, { 'iii-cloud::connect': err })
    await click(btn('Sign in with your browser'))
    expect(el.querySelector('[role=alert]')?.textContent ?? '').not.toBe('')
    expect(text()).toContain('Sign in with your browser')
  })

  it('forgets who was signed in when the screen goes', async () => {
    setSwitchedFrom('ana@example.com')
    await mount({ ...base, connection: signedOut, project: null } as Status)
    await act(async () => root.render(<span />))
    expect(getSwitchedFrom()).toBeNull()
  })
})
