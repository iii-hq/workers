import { describe, expect, it, vi } from 'vitest'
import { describeComposerEffort } from './describeComposerEffort'
import type { ProviderOptionDescriptor } from './lib/types'
import { traitsSelection } from './traits'

/** Rows as `router::models::list` sends them (`option_descriptors`). */
const effort = (...ids: string[]): ProviderOptionDescriptor => ({
  id: 'effort',
  label: 'Reasoning',
  type: 'select',
  role: 'reasoning',
  options: ids.map((id, index) => ({
    id,
    label: id === 'xhigh' ? 'Extra High' : id[0].toUpperCase() + id.slice(1),
    ...(index === 0 ? { isDefault: true } : {}),
  })),
})
const tiers: ProviderOptionDescriptor = {
  id: 'serviceTier',
  label: 'Speed',
  type: 'select',
  options: [
    { id: 'default', label: 'Standard', isDefault: true },
    { id: 'fast', label: 'Fast' },
    { id: 'ultrafast', label: 'Ultrafast' },
  ],
}
const read = (
  optionDescriptors: ProviderOptionDescriptor[],
  modelOptions?: Array<{ id: string; value: string | boolean }>,
) => {
  const onModelOptionsChange = vi.fn()
  const input = {
    instanceId: 'iii',
    model: 'openai::gpt',
    models: [
      {
        slug: 'openai::gpt',
        name: 'GPT',
        capabilities: { optionDescriptors },
      },
    ],
    modelOptions,
    onModelOptionsChange,
  }
  return {
    traits: traitsSelection(input),
    trigger: describeComposerEffort(input, 'label', 'sm').detail,
    onModelOptionsChange,
  }
}

describe('the options iii’s router lists', () => {
  it('writes the effort with every change, also when it is the default', () => {
    const { traits, onModelOptionsChange } = read([
      effort('default', 'off', 'low', 'high'),
      { id: 'fastMode', label: 'Fast Mode', type: 'boolean' },
    ])
    traits.changeBoolean('fastMode', true)
    expect(onModelOptionsChange).toHaveBeenCalledWith(
      [
        { id: 'effort', value: 'default' },
        { id: 'fastMode', value: true },
      ],
      'fastMode',
    )
  })

  it('names Off and Default on the trigger', () => {
    const levels = [effort('default', 'off', 'low', 'high')]
    expect(read(levels).trigger).toBe('Default')
    expect(read(levels, [{ id: 'effort', value: 'off' }]).trigger).toBe('Off')
  })

  it('says nothing about the speed while it is the standard one', () => {
    const levels = [effort('high', 'low'), tiers]
    expect(read(levels).trigger).toBe('High')
    expect(
      read(levels, [{ id: 'serviceTier', value: 'ultrafast' }]).trigger,
    ).toBe('High Ultrafast')
  })
})
