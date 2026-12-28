import { expect, it, vi } from 'vitest'
import type { AgentOption } from '@/lib/backend/acp-options'
import type { ModelOption } from '@/types/chat'
import { pickForAgent, pillOptions, withAgentValues } from './pill-options'
import type { AgentOptionsHandle } from './use-agent-options'

const toggle = (id: string, value: boolean | null = false): AgentOption => ({
  id,
  name: id,
  description: null,
  type: 'boolean',
  permission: false,
  value,
  values: [],
})
const list = (id: string, value: string, ...values: string[]): AgentOption => ({
  ...toggle(id),
  type: 'select',
  value,
  values: values.map((one) => ({ value: one, name: one, description: null })),
})
const handle = (
  options: AgentOption[],
  over: { chosen?: boolean; error?: string } = {},
) => {
  const { chosen = false, error = null } = over
  const pick = vi.fn()
  return {
    view: { rev: 1, options, chosen, asks: true, autoAllow: false as const },
    error,
    refresh: () => {},
    pick,
    reset: () => {},
  }
}
const model: ModelOption = {
  id: 'one::luna',
  label: 'Luna',
  optionDescriptors: [
    { id: 'mode', label: 'Mode', type: 'select', role: 'mode', options: [] },
    {
      id: 'effort',
      label: 'Reasoning',
      type: 'select',
      options: [{ id: 'high', label: 'High' }],
    },
    { id: 'fastMode', label: 'Fast', type: 'boolean' },
    {
      id: 'depth',
      label: 'Depth',
      type: 'select',
      options: [
        { id: 'flat', label: 'Flat', isDefault: true },
        { id: 'deep', label: 'Deep' },
      ],
    },
  ],
}
const mode = list('mode', 'plan', 'plan')
/** As Codex has it: a list of two words for the model's switch. */
const fast = (value: boolean | null = false): AgentOption => ({
  ...list('fast-mode', value ? 'on' : 'off', 'on', 'off'),
  modelOption: { id: 'fastMode', value },
})
const depth = (value: string) => list('depth', value, 'flat', 'deep', 'abyss')
const pill = (of: AgentOptionsHandle | null) =>
  of?.view.options.map(({ id }) => id)
const shown = (of: AgentOptionsHandle | null) =>
  withAgentValues([model], model.id, of)[0].optionDescriptors?.map((one) => [
    one.id,
    one.currentValue,
  ])

it('has each option in one place: the mode in the pill, the model’s in the picker', () => {
  const agent = handle([mode, fast(true), depth('deep'), toggle('web', true)])
  expect(pill(pillOptions(agent, model))).toEqual(['mode', 'web'])
  expect(shown(agent)).toEqual([
    ['effort', undefined],
    ['fastMode', true],
    ['depth', 'deep'],
  ])
})

it('shows no option before the agent told of it', () => {
  expect(shown(null)).toEqual([['effort', undefined]])
  const other = { ...model, id: 'one::sol' }
  expect(withAgentValues([other], model.id, null)[0]).toBe(other)
})

it('shows the model’s own for a value it does not have, or that is not known', () => {
  expect(shown(handle([fast(null), depth('abyss')]))).toEqual([
    ['effort', undefined],
    ['fastMode', undefined],
    ['depth', undefined],
  ])
})

it('writes a click to the agent in its own words', () => {
  const agent = handle([mode, fast(), depth('flat'), toggle('fast')])
  pickForAgent(agent, [{ id: 'fastMode', value: true }])
  pickForAgent(agent, [{ id: 'depth', value: 'deep' }])
  pickForAgent(agent, [{ id: 'gone', value: true }])
  expect(agent.pick.mock.calls).toEqual([
    ['fast-mode', 'on', true],
    ['depth', 'deep', 'deep'],
  ])
})

it('leaves a switch in the pill when it can’t tell the agent’s words for it', () => {
  const odd: AgentOption = {
    ...list('speed', 'warp', 'warp', 'impulse'),
    modelOption: { id: 'fastMode', value: true },
  }
  expect(pill(pillOptions(handle([odd]), model))).toEqual(['speed'])
  expect(shown(handle([odd]))).toEqual([['effort', undefined]])
})

it('keeps an empty pill for a pick to reset or a refusal to say', () => {
  const only = [fast()]
  expect(pillOptions(handle(only), model)).toBeNull()
  expect(pill(pillOptions(handle(only, { chosen: true }), model))).toEqual([])
  const refused = handle(only, { error: 'not now' })
  expect(pillOptions(refused, model)?.error).toBe('not now')
})

it('stays as it was where the model lists nothing, as behind an older harness', () => {
  const agent = handle([mode, fast(), list('effort', 'high', 'high')])
  const old: ModelOption = {
    id: model.id,
    label: 'Luna',
    reasoningEfforts: [{ effort: 'high' }],
  }
  expect(pillOptions(agent, old)).toBe(agent)
  expect(pillOptions(agent, undefined)).toBe(agent)
  expect(withAgentValues([old], old.id, agent)[0]).toBe(old)
})
