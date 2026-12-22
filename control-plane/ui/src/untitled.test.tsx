// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { type Names, startOf, untitled, useAskedNames, withName } from './untitled'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const fresh = { id: 'a', kind: 'agent.session', name: 'Agent session' }

describe('a session with no title', () => {
  it('starts as what was asked, in one line', () => {
    expect(startOf('\n  Read the   README\nand say what it is')).toBe('Read the README')
    expect(startOf('Read the README of this project and say, in three short topics, what it does')).toBe('Read the README of this project and say, in three short…')
    expect(startOf('x'.repeat(80))).toBe(`${'x'.repeat(60)}…`)
    expect(startOf('  ')).toBe('')
  })
  it('gives the name up as soon as it has one, and nothing else takes it', () => {
    const names = new Map([['a', 'Read the README']])
    expect(withName(fresh, 'a', names).name).toBe('Read the README')
    expect(withName({ ...fresh, name: 'README summary' }, 'a', names).name).toBe('README summary')
    expect([untitled({ kind: 'workflow.run', name: '' }), untitled({ kind: 'agent.session', name: '' })]).toEqual([false, true])
  })
})

describe('reading what was asked', () => {
  const mounted: Array<() => void> = []
  afterEach(() => {
    for (const unmount of mounted.splice(0)) unmount()
  })
  it('asks once per session, finds the session of a row, and tries again when it was not there yet', async () => {
    let said = ''
    const call = vi.fn(async (id: string) => (id === 'session::messages' ? { messages: said ? [{ message: { content: said } }] : [] } : { activity: { external_id: 's' } }))
    const iii = { call } as unknown as Host['iii']
    let names: Names = new Map()
    function Probe({ works }: { works: (typeof fresh)[] }) {
      names = useAskedNames(iii, works)
      return null
    }
    const root = createRoot(document.createElement('div'))
    mounted.push(() => act(() => root.unmount()))
    const list = (works: (typeof fresh)[]) => act(async () => root.render(<Probe works={works} />))
    await list([fresh])
    expect(names.size).toBe(0)
    said = 'Read the README'
    await list([fresh])
    expect(names.get('a')).toBe('Read the README')
    expect(call).toHaveBeenCalledWith('session::messages', expect.objectContaining({ session_id: 's' }))
    const calls = call.mock.calls.length
    await list([fresh])
    expect(call).toHaveBeenCalledTimes(calls)
  })
})
