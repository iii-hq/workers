import { expect, it } from 'vitest'
import { BUILT_IN_CATALOG, harnessEntry } from '@/lib/harnesses'
import { parseHarnessSwitch } from '@/lib/sessions/handover'
import type { Message } from '@/types/chat'
import { knownAgents } from './use-known-agents'

const move = (from: [string, string], to: [string, string]): Message => ({
  id: `${from[0]}-${to[0]}`,
  role: 'system',
  kind: 'harness-switch',
  tone: 'info',
  content: '',
  createdAt: 1,
  harnessSwitch:
    parseHarnessSwitch('harness_switch', {
      from: from[0],
      to: to[0],
      state: 'done',
      old_agent: { name: from[1] },
      new_agent: { name: to[1] },
    }) ?? undefined,
})

it('has the names of the earlier agents and of each move, the newest last', () => {
  expect(
    knownAgents({
      sessionMetadata: {
        earlier_harnesses: [
          { harness: 'acp-one', name: 'One of old', until: 1 },
          { harness: 'acp-zero', name: 'Agent Zero', until: 1 },
          { harness: 7 },
          null,
        ],
      },
      messages: [move(['acp-one', 'Agent One'], ['acp-two', 'Agent Two'])],
    }),
  ).toEqual({
    'acp-zero': 'Agent Zero',
    'acp-one': 'Agent One',
    'acp-two': 'Agent Two',
  })
  expect(knownAgents({ sessionMetadata: undefined, messages: [] })).toEqual({})
})

it('names an agent the list lacks, and leaves a listed one alone', () => {
  const names = { 'acp-one': 'Agent One', iii: 'Old name' }
  const catalog = { ...BUILT_IN_CATALOG, names }
  expect(harnessEntry(catalog, 'acp-one').name).toBe('Agent One')
  expect(harnessEntry(catalog, 'acp-three').name).toBe('acp-three')
  expect(harnessEntry(catalog, 'iii').name).toBe('iii')
})
