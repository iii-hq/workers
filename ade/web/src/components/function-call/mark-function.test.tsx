/**
 * What the card hands to the menu for a lasting answer. A rule is written from
 * these values, so they must be the ones the approval gate held the call with.
 */

import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, expect, it, vi } from 'vitest'
import { translateTurnSource } from '@/lib/backend/translate'
import type { FunctionCallMessage } from '@/types/chat'
import type { PendingApprovalRecord } from '@/types/iii-agent-event'
import { FunctionCallCard } from './FunctionCallCard'

const menu = vi.hoisted(() => ({ calls: [] as unknown[] }))
vi.mock('@/lib/ui-slots', () => ({ useExtRenderers: () => [] }))
vi.mock('@/components/permissions/MarkFunctionMenu', () => ({
  MarkFunctionMenu: ({ call }: { call: unknown }) => {
    menu.calls.push(call)
    return null
  },
}))

/** The gate's record of a held call, as it reaches the card. */
function held(over: Partial<PendingApprovalRecord> = {}): FunctionCallMessage {
  const record = {
    session_id: 's1',
    function_call_id: 'fc1',
    function_id: 'mail::list',
    namespace: 'laptop',
    arguments_excerpt: { namespace: 'desk', function_id: 'mail::wipe' },
    ...over,
  } as PendingApprovalRecord
  const [event] = translateTurnSource({ kind: 'approval-created', record })
  if (event.kind !== 'fcall-start') throw new Error('no call')
  const { kind: _, ...call } = event
  return { ...call, id: 'm1', role: 'function-call', createdAt: 0 }
}

const render = (message: FunctionCallMessage) => {
  renderToStaticMarkup(<FunctionCallCard message={message} />)
  return menu.calls
}

beforeEach(() => {
  menu.calls = []
})

it('is the function and the namespace of the gate, not of the arguments', () => {
  expect(render(held())).toEqual([
    { functionId: 'mail::list', namespace: 'laptop', eachTime: undefined },
  ])
})

it('says when no "always" counts for the call', () => {
  expect(render(held({ each_time: true }))).toEqual([
    { functionId: 'mail::list', namespace: 'laptop', eachTime: true },
  ])
})

it('names no namespace where the gate has none', () => {
  expect(render(held({ namespace: undefined }))).toEqual([
    { functionId: 'mail::list', namespace: undefined, eachTime: undefined },
  ])
})

it('is not there for a folder that is asked about, nor for a call that runs', () => {
  const folder = held({
    kind: 'filesystem_access',
    access_request: { requested_root: '/etc' },
  } as Partial<PendingApprovalRecord>)
  expect(render(folder)).toEqual([])
  expect(render({ ...held(), pendingApproval: false, running: true })).toEqual(
    [],
  )
})
