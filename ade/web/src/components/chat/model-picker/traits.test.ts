import { describe, expect, it, vi } from 'vitest'
import type { DraftPrompt } from '@/lib/prompt-words'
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

  it('has the word in the prompt for a level, and locks the others when it stands in the text', () => {
    const setPrefix = vi.fn()
    const from = (prompt: Partial<DraftPrompt>) =>
      open({
        prompt: {
          at: 'none',
          word: null,
          isCommand: false,
          setPrefix,
          ...prompt,
        },
      })
    const word = 'ultrathink'
    const none = from({})
    expect(none.traits.promptLevels.map(({ id }) => id)).toEqual([word])
    none.traits.changeSelect(select('effort'), word)
    expect(setPrefix).toHaveBeenLastCalledWith(word)
    // It is written into the prompt, never sent as an option.
    expect(none.onModelOptionsChange).not.toHaveBeenCalled()

    setPrefix.mockClear()
    const prefix = from({ at: 'prefix', word })
    expect(prefix.traits.selectValue(select('effort'))).toBe(word)
    prefix.traits.changeSelect(select('effort'), word)
    prefix.traits.changeSelect(select('contextWindow'), '1m')
    expect(setPrefix).not.toHaveBeenCalled()
    prefix.traits.changeSelect(select('effort'), 'xhigh')
    expect(setPrefix).toHaveBeenLastCalledWith(null)
    expect(prefix.onModelOptionsChange).toHaveBeenCalledTimes(2)

    setPrefix.mockClear()
    const body = from({ at: 'body', word })
    body.traits.changeSelect(select('effort'), 'xhigh')
    expect(body.traits.promptInBodyText).toBe(true)
    expect(body.onModelOptionsChange).not.toHaveBeenCalled()
    const command = from({ isCommand: true })
    command.traits.changeSelect(select('effort'), word)
    expect(command.traits.promptLevels).toEqual([])
    expect(setPrefix).not.toHaveBeenCalled()
    // A field without a draft has no place for the word.
    expect(open().traits.promptLevels).toEqual([])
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
