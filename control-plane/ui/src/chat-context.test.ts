import { beforeEach, describe, expect, it } from 'vitest'
import { chooseContext, clearContext, effectiveContext, followSelection, getChatState, pinContext, resetChat, setChatSession, setSelection, showBeside, subscribeChat, unpinContext } from './chat-context'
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

describe('showing a conversation beside Activity (D-10)', () => {
  it('opens one panel: the screen, and no second request through selectConversation', () => {
    const calls: string[] = []
    const host = {
      panels: { openScreen: (r: { screen: string }) => calls.push(`screen ${r.screen}`) },
      chat: { selectConversation: (id: string) => calls.push(`select ${id}`) },
    } as unknown as Parameters<typeof showBeside>[0]
    showBeside(host, 's1')
    expect(calls).toEqual(['screen chat:s1'])
    expect(getChatState().open).toBe(true)
  })

  it('selects the conversation when the console has no screens', () => {
    const calls: string[] = []
    showBeside({ chat: { selectConversation: (id: string) => calls.push(id) } } as unknown as Parameters<typeof showBeside>[0], 's2')
    expect(calls).toEqual(['s2'])
  })
})
