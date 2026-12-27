import { describe, expect, it, vi } from 'vitest'
import type { ProviderOptionDescriptor } from './lib/types'
import { getTraitsSectionVisibility, traitsSelection } from './traits'

const optionDescriptors: ProviderOptionDescriptor[] = [
  {
    id: 'effort',
    label: 'Reasoning',
    type: 'select',
    options: [
      { id: 'high', label: 'High', isDefault: true },
      { id: 'xhigh', label: 'Extra High' },
      { id: 'ultrathink', label: 'Ultrathink' },
    ],
    promptInjectedValues: ['ultrathink'],
  },
  {
    id: 'contextWindow',
    label: 'Context window',
    type: 'select',
    options: [
      { id: '200k', label: '200k', isDefault: true },
      { id: '1m', label: '1M' },
    ],
  },
  { id: 'ultracode', label: 'Ultracode', type: 'boolean' },
  { id: 'fastMode', label: 'Fast Mode', type: 'boolean' },
]
const models = [
  { slug: 'a::opus', name: 'Opus', capabilities: { optionDescriptors } },
]
const select = (id: string) => {
  const found = optionDescriptors.find((option) => option.id === id)
  if (found?.type !== 'select') throw new Error(`${id} is no choice`)
  return found
}
const open = (over: Partial<Parameters<typeof traitsSelection>[0]> = {}) => {
  const onModelOptionsChange = vi.fn()
  const traits = traitsSelection({
    instanceId: 'claude-code',
    models,
    model: 'a::opus',
    onModelOptionsChange,
    ...over,
  })
  return { traits, onModelOptionsChange }
}

describe('what is chosen for a model', () => {
  it('offers every option the model lists, whatever it is called', () => {
    const { traits } = open()
    expect(traits.descriptors.map(({ id }) => id)).toEqual([
      'effort',
      'contextWindow',
      'ultracode',
      'fastMode',
    ])
    expect(traits.selectValue(select('effort'))).toBe('high')
  })

  it('writes a changed option and keeps the others', () => {
    const modelOptions = [{ id: 'effort', value: 'xhigh' }]
    const { traits, onModelOptionsChange } = open({ modelOptions })
    traits.changeBoolean('ultracode', true)
    expect(onModelOptionsChange).toHaveBeenLastCalledWith(
      [
        { id: 'effort', value: 'xhigh' },
        { id: 'contextWindow', value: '200k' },
        { id: 'ultracode', value: true },
      ],
      'ultracode',
    )
    traits.changeSelect(select('contextWindow'), '1m')
    expect(onModelOptionsChange.mock.lastCall?.[0]).toContainEqual({
      id: 'contextWindow',
      value: '1m',
    })
  })

  it('shows Ultrathink from the prompt, and locks the levels only when it stands in the text', () => {
    const prefix = open({ promptUltrathink: 'prefix' })
    expect(prefix.traits.selectValue(select('effort'))).toBe('ultrathink')
    prefix.traits.changeSelect(select('effort'), 'xhigh')
    expect(prefix.onModelOptionsChange).toHaveBeenCalled()
    const body = open({ promptUltrathink: 'body' })
    body.traits.changeSelect(select('effort'), 'xhigh')
    // The change is refused where the prompt is edited; the note says why.
    expect(body.traits.ultrathinkInBodyText).toBe(true)
  })

  it('still says what was chosen for a model that is away', () => {
    const away = getTraitsSectionVisibility({
      models: [],
      model: 'a::gone',
      modelOptions: [
        { id: 'effort', value: 'max' },
        { id: 'ultracode', value: true },
      ],
    })
    expect(away.modelIsUnavailable).toBe(true)
    expect(away.descriptors.map(({ label }) => label)).toEqual([
      'Effort',
      'Ultracode',
    ])
  })
})
