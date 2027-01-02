// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ChatGrouping } from '@/hooks/use-chat-grouping'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import {
  blue,
  chat,
  engine,
  group,
  grouping,
  red,
} from '../sidebar/groups/list-test-kit'
import { type GroupActions, useGroupActions } from './use-group-actions'

let actions: GroupActions
let failure: string | null
let root: Root

function Probe({ over }: { over: ChatGrouping }) {
  const [shown, setShown] = useState(engine.shown)
  engine.show = (next) => {
    engine.shown = next
    setShown(next)
  }
  failure = useListFailure()
  actions = useGroupActions(over, shown)
  return null
}
const start = (chats: Conversation[], over: Partial<ChatGrouping> = {}) => {
  engine.shown = chats
  act(() => root.render(<Probe over={{ ...grouping, ...over }} />))
}
/** Another device does this. */
const elsewhere = (id: string, extra: Partial<Conversation>) =>
  act(() =>
    engine.show(
      engine.shown.map((c) => (c.id === id ? { ...c, ...extra } : c)),
    ),
  )
const undo = () => act(async () => currentUndo()?.undo())
const groupOf = (id: string) =>
  engine.shown.find((c) => c.id === id)?.chatGroup?.name

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Object.assign(engine, { calls: [], others: [], refuses: undefined })
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await undo()
  act(() => {
    root.unmount()
    tellListFailure(null)
  })
  vi.unstubAllGlobals()
})

it('joins a group as it is by now, and never writes its old look over it', async () => {
  start([chat('a', { chatGroup: red }), chat('r', { chatGroup: red })])
  await act(async () => actions.leave('a'))
  elsewhere('r', { chatGroup: { ...red, name: 'Ruby', revision: 2 } })
  await undo()
  expect(engine.calls).toEqual(['assign a -', 'assign a Ruby'])
  expect(groupOf('r')).toBe('Ruby')
  // One that only the engine knows: tried as a new one, which it refuses.
  engine.others = [group('Old', 5, { revision: 4 })]
  await act(async () => void (await actions.join('a', group('Old', 5))))
  expect(engine.calls.slice(2)).toEqual(['save Old a', 'assign a Old'])
})

it('leaves a chat where another device put it since', async () => {
  start([chat('a'), chat('r', { chatGroup: red })])
  await act(async () => void (await actions.join('a', red)))
  elsewhere('a', { chatGroup: blue })
  await undo()
  expect(engine.calls).toEqual(['assign a Red'])
  expect(groupOf('a')).toBe('Blue')
  expect(failure).toBe('“a” stays as it is: it is in “Blue” by now.')

  await act(async () => actions.leave('r'))
  elsewhere('r', { chatGroup: blue })
  await undo()
  expect(groupOf('r')).toBe('Blue')
  expect(failure).toContain('“r” stays as it is')
})

it('says nothing when the chat is back already', async () => {
  start([chat('a'), chat('r', { chatGroup: red })])
  await act(async () => void (await actions.join('a', red)))
  elsewhere('a', { chatGroup: undefined })
  await undo()
  expect(engine.calls).toEqual(['assign a Red'])
  expect(failure).toBeNull()
})

it('brings an ended group back without those that joined another since', async () => {
  start(['a', 'b', 'c'].map((id) => chat(id, { chatGroup: red })))
  await act(async () => actions.ungroup(red))
  elsewhere('b', { chatGroup: blue })
  await undo()
  expect(engine.calls).toEqual(['remove Red', 'save Red a,c'])
  expect(groupOf('b')).toBe('Blue')
  expect(failure).toBe('“b” stays as it is: it is in “Blue” by now.')
})

it('brings back a big group in calls the engine takes', async () => {
  const ids = Array.from({ length: 1_100 }, (_, i) => `m${i}`)
  start(ids.map((id) => chat(id, { chatGroup: { ...red, revision: 7 } })))
  await act(async () => actions.ungroup({ ...red, revision: 7 }))
  await undo()
  const sizes = engine.calls
    .slice(1)
    .map((call) => [call.split(' ')[0], call.split(',').length])
  expect(sizes).toEqual([
    ['save', 500],
    ['assign', 500],
    ['assign', 100],
  ])
  expect(new Set(ids.map(groupOf))).toEqual(new Set(['Red']))
})

it('keeps the way back for what was taken out when it failed halfway', async () => {
  start([chat('a', { chatGroup: red }), chat('b', { chatGroup: red })], {
    remove: async () => {
      engine.show([chat('a'), engine.shown[1]])
      return { error: new Error('offline'), members: ['a'] }
    },
  })
  await act(async () => actions.ungroup(red))
  expect(failure).toBe('“Red” still has some of its chats: offline')
  await undo()
  expect(engine.calls).toEqual(['assign a Red'])
  expect(groupOf('a')).toBe('Red')
})

it('moves several in one call, and one undo takes each back to where it was', async () => {
  start([
    chat('r', { chatGroup: red }),
    chat('n'),
    chat('b', { chatGroup: blue }),
    chat('b2', { chatGroup: blue }),
  ])
  await act(async () => void (await actions.join(['r', 'n'], blue)))
  expect(engine.calls).toHaveLength(1)
  expect(['r', 'n'].map(groupOf)).toEqual([blue.name, blue.name])
  expect(currentUndo()?.text).toBe(`2 chats added to “${blue.name}”`)
  await undo()
  expect(['r', 'n', 'b'].map(groupOf)).toEqual([red.name, undefined, blue.name])
})

it('makes a group of several, and takes them out of it together', async () => {
  start([chat('a'), chat('b'), chat('c')])
  await act(
    async () => void (await actions.create(['a', 'b'], { name: 'New' })),
  )
  expect(['a', 'b', 'c'].map(groupOf)).toEqual(['New', 'New', undefined])
  engine.calls = []
  await act(async () => actions.leave(['a', 'b']))
  expect(engine.calls).toHaveLength(1)
  expect(['a', 'b'].map(groupOf)).toEqual([undefined, undefined])
})
