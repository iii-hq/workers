import { expect, it } from 'vitest'
import { modelOptionsForSend } from './iii-options'
import type { ProviderOptionDescriptor } from './types'

const mode = {
  id: 'mode',
  label: 'Mode',
  type: 'select' as const,
  role: 'mode' as const,
  options: [
    { id: 'default', label: 'Ask first' },
    { id: 'plan', label: 'Plan' },
  ],
  currentValue: 'default',
}
const optionDescriptors: ProviderOptionDescriptor[] = [
  {
    id: 'effort',
    label: 'Reasoning',
    type: 'select',
    role: 'reasoning',
    options: [
      { id: 'low', label: 'Low' },
      { id: 'high', label: 'High', isDefault: true },
    ],
  },
  mode,
]
it('sends only what the model lists, after a switch from one with Ultracode', () => {
  const chosen = [
    { id: 'effort', value: 'max' },
    { id: 'ultracode', value: true },
    { id: 'contextWindow', value: '1m' },
    { id: 'mode', value: 'plan' },
  ]
  // `max` is no level of this model either: its default goes out.
  expect(modelOptionsForSend(optionDescriptors, chosen)).toEqual([
    { id: 'effort', value: 'high' },
  ])
  expect(modelOptionsForSend([], chosen)).toEqual([])
})

it('sends nothing for a chat where nothing was chosen', () => {
  expect(modelOptionsForSend(optionDescriptors, undefined)).toBeUndefined()
})
