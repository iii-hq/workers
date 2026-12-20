import { beforeEach, describe, expect, it } from 'vitest'
import { chooseContext, clearContext, effectiveContext, followSelection, getChatState, pinContext, resetChat, setChatSession, setSelection, subscribeChat, unpinContext } from './chat-context'
import { MACHINE_CONTEXT } from './company'

const project = { kind: 'project' as const, label: 'Project A', project_id: 'p1' }
const agent = { kind: 'agent' as const, label: 'Agent session', project_id: 'p1', activity_id: 'a1' }

describe('the chat context store', () => {
  beforeEach(resetChat)

  it('follows the selection by default', () => {
    expect(effectiveContext()).toEqual(MACHINE_CONTEXT)
    setSelection(project)
    expect(effectiveContext()).toEqual(project)
    setSelection(agent)
    expect(effectiveContext().label).toBe('Agent session')
  })

  it('stops following once a target is chosen, and × goes back to this machine', () => {
    setSelection(project)
    chooseContext(agent)
    setSelection(project)
    expect(effectiveContext().kind).toBe('agent')
    clearContext()
    expect(effectiveContext()).toEqual(MACHINE_CONTEXT)
    followSelection()
    expect(effectiveContext()).toEqual(project)
  })

  it('keeps a pinned context when the selection changes, until unpinned', () => {
    setSelection(project)
    pinContext()
    setSelection(agent)
    expect(effectiveContext()).toMatchObject({ kind: 'project', pinned: true })
    unpinContext()
    expect(effectiveContext().kind).toBe('agent')
  })

  it('tells listeners only about real changes', () => {
    let n = 0
    const off = subscribeChat(() => (n += 1))
    setSelection(project)
    setSelection({ ...project })
    setChatSession('s1')
    setChatSession('s1')
    off()
    expect(n).toBe(2)
    expect(getChatState().sessionId).toBe('s1')
  })
})
