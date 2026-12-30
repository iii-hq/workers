import { describe, expect, it } from 'vitest'
import { catalogRowsToModelOptions, parseModelRows } from '@/lib/models-catalog'
import type { ModelOption } from '@/types/chat'
import {
  chosenOptions,
  hasEffort,
  nextEffort,
  optionDescriptorsOf,
  pickerModels,
  steppedEffort,
  toggledFast,
} from './iii-models'
import type { ProviderOptionDescriptor } from './types'

const read = (row: object, takesOptions = true) =>
  catalogRowsToModelOptions(
    parseModelRows(
      [{ id: 'm', provider: 'p', display_name: 'M 1', ...row }],
      takesOptions,
    ),
  )[0]

describe('what can be chosen for a model', () => {
  it('is the list its row carries, whatever is in it', () => {
    const list = [
      {
        id: 'effort',
        label: 'Reasoning',
        type: 'select',
        role: 'reasoning',
        options: [
          { id: 'low', label: 'Low' },
          { id: 'max', label: 'Max', isDefault: true },
        ],
        promptInjectedValues: ['ultrathink'],
      },
      { id: 'ultracode', label: 'Ultracode', type: 'boolean' },
    ]
    const junk = [null, { id: 'x', type: 'slider' }, { type: 'boolean' }]
    expect(
      optionDescriptorsOf(read({ option_descriptors: [...list, ...junk] })),
    ).toEqual(list)
    // An empty list is an answer: nothing can be chosen, whatever older fields say.
    expect(
      optionDescriptorsOf(
        read({ option_descriptors: [], supports_thinking: true }),
      ),
    ).toEqual([])
  })

  it('is not taken from a harness that would drop the choice', () => {
    const row = {
      supports_thinking: false,
      option_descriptors: [{ id: 'web', label: 'Web', type: 'boolean' }],
    }
    expect(optionDescriptorsOf(read(row))).toHaveLength(1)
    expect(optionDescriptorsOf(read(row, false))).toEqual([])
  })

  it('comes from the older fields where a router sends no list', () => {
    const [effort, fast] = optionDescriptorsOf(
      read({
        supports_thinking: true,
        supports_thinking_off: true,
        reasoning_efforts: [
          { effort: 'max' },
          { effort: 'none' },
          { effort: 'low' },
        ],
        speeds: [{ speed: 'fast', description: 'Twice the price' }],
      }),
    )
    expect(
      effort.type === 'select' && effort.options.map((option) => option.id),
    ).toEqual(['default', 'off', 'low', 'max'])
    expect(fast).toMatchObject({ id: 'fastMode', type: 'boolean' })
    // Where the router says which level the model runs at, Default names it.
    const [named] = optionDescriptorsOf(
      read({ reasoning_efforts: [{ effort: 'xhigh', default: true }] }),
    )
    expect(named.type === 'select' && named.options[0].label).toBe(
      'Default (Extra High)',
    )
    expect(optionDescriptorsOf(read({}))).toEqual([])
  })
})

describe('the levels', () => {
  const levels = (...efforts: string[]) => {
    const [effort] = optionDescriptorsOf(
      read({
        supports_thinking: true,
        supports_thinking_off: false,
        reasoning_efforts: efforts.map((id) => ({
          effort: id,
          description: `About ${id}`,
        })),
      }),
    )
    return effort.type === 'select' ? effort.options.slice(1) : []
  }

  it('are all there in the model’s order, also ones nobody knows', () => {
    const real = 'low medium high xhigh max ultra persistent'.split(' ')
    expect(levels(...real).map(({ label }) => label)).toEqual([
      'Low',
      'Medium',
      'High',
      'Extra High',
      'Max',
      'Ultra',
      'Persistent',
    ])
    expect(levels(...real).at(-1)?.description).toBe('About persistent')
    expect(
      levels('low', 'very_low-key', 'high').map(({ label }) => label),
    ).toEqual(['Low', 'Very Low Key', 'High'])
  })

  it('are walked by the keyboard without one that needs its note read', () => {
    const option = read({
      reasoning_efforts: [
        { effort: 'low' },
        { effort: 'ultra' },
        { effort: 'persistent' },
      ],
    })
    expect(nextEffort(option, 'ultra')).toBe('default')
    expect(nextEffort(option, 'persistent')).toBe('default')
  })

  it('are turned round where a provider lists the most first', () => {
    expect(
      levels('persistent', 'ultra', 'max', 'low').map(({ id }) => id),
    ).toEqual(['low', 'max', 'ultra', 'persistent'])
  })
})

describe('the picker’s models', () => {
  const providerName = (id: string) => id.toUpperCase()
  const options = catalogRowsToModelOptions(
    parseModelRows([
      { id: 'a', provider: 'api', display_name: 'Claude Opus 4.8' },
      { id: 'b', provider: 'plan', display_name: 'Claude Opus 4.8 (Plan)' },
      { id: 'c', provider: 'api', display_name: 'Claude Old 1', legacy: true },
    ]),
  )

  it('names the provider only where a model comes from two', () => {
    expect(
      pickerModels(options, { providerName }).map(
        ({ name, subProvider, isLegacy }) => [name, subProvider, isLegacy],
      ),
    ).toEqual([
      ['Old 1', undefined, true],
      ['Opus 4.8', 'API', undefined],
      ['Opus 4.8', 'PLAN', undefined],
    ])
  })

  it('names who made a model where one agent runs several makers’', () => {
    const rows = [
      ['one', 'GPT 6.3 Astra', 'openai'],
      ['two', 'Grok 4.7'],
      // An id says nothing of its maker.
      ['claude-three', 'Kimi K3'],
      ['four', 'Renamed', 'google'],
    ].map(([id, display_name, maker]) => ({
      id,
      display_name,
      maker,
      provider: 'agent',
    }))
    const list = catalogRowsToModelOptions(parseModelRows(rows))
    const named = (byMaker: boolean) =>
      Object.fromEntries(
        pickerModels(list, { providerName: () => 'Agent', byMaker }).map(
          ({ name, provider, maker }) => [name, [provider, maker]],
        ),
      )
    expect(named(true)).toEqual({
      'GPT-6.3 Astra': ['OpenAI', 'openai'],
      'Grok 4.7': ['xAI', 'xai'],
      'Kimi K3': ['Agent', undefined],
      Renamed: ['Google', 'google'],
    })
    // iii's own names who serves it: that is what one pays.
    expect(named(false)['GPT-6.3 Astra']).toEqual(['Agent', undefined])
  })

  it('keeps the chat’s model while its provider is away, not while it reads', () => {
    const away = { providerName, current: 'gone::gpt-5.5' }
    expect(pickerModels(options, away)[0]).toMatchObject({
      slug: 'gone::gpt-5.5',
      name: 'GPT-5.5',
      isUnavailable: true,
    })
    expect(pickerModels(options, { ...away, loading: true })).toHaveLength(3)
  })
})

describe('what a chat chose, as choices of the model', () => {
  const field: ModelOption = {
    id: 'a::1',
    label: 'One',
    reasoningEfforts: [{ effort: 'low' }, { effort: 'max' }],
    speeds: [{ speed: 'fast' }],
  }
  const effort = {
    id: 'effort',
    label: 'Reasoning',
    type: 'select' as const,
    options: [
      { id: 'low', label: 'Low', isDefault: true },
      { id: 'max', label: 'Max' },
    ],
  }
  // The person's own settings have Fast on.
  const agent: ModelOption = {
    id: 'b::1',
    label: 'Agent',
    optionDescriptors: [
      effort,
      { id: 'fastMode', label: 'Fast', type: 'boolean', currentValue: true },
    ],
  }
  const standard = { thinkingLevel: 'default', speed: 'standard' }

  it('takes the speed from its field where the row has speeds', () => {
    expect(
      chosenOptions(field, {
        thinkingLevel: 'max',
        speed: 'fast',
        modelOptions: [{ id: 'fastMode', value: false }],
      }),
    ).toEqual([
      { id: 'effort', value: 'max' },
      { id: 'fastMode', value: true },
    ])
    expect(
      chosenOptions(field, { ...standard, thinkingLevel: 'xhigh' }),
    ).toEqual([{ id: 'fastMode', value: false }])
  })

  it('leaves an agent’s own Fast alone until someone chose', () => {
    expect(chosenOptions(agent, { ...standard, speed: 'fast' })).toEqual([])
    const off = [{ id: 'fastMode', value: false }]
    expect(chosenOptions(agent, { ...standard, modelOptions: off })).toEqual(
      off,
    )
  })

  it('steps through the levels the picker shows, round and round', () => {
    const walk = (option: ModelOption, from = 'default') => {
      const seen = [from]
      for (let level = nextEffort(option, from); level; ) {
        if (seen.includes(level)) break
        seen.push(level)
        level = nextEffort(option, level)
      }
      return seen
    }
    // As OpenRouter lists them: `none` is what Off already says.
    const reasoningEfforts = [
      { effort: 'none' },
      { effort: 'high' },
      { effort: 'low' },
    ]
    const router = { ...field, reasoningEfforts, supportsThinkingOff: true }
    expect(walk(router)).toEqual(['default', 'off', 'low', 'high'])
    expect(
      chosenOptions(router, { ...standard, thinkingLevel: 'none' }),
    ).toContainEqual({ id: 'effort', value: 'off' })
    // Without an Off it is the only way to say so, and stays.
    expect(walk({ ...field, reasoningEfforts })).toEqual([
      'default',
      'none',
      'low',
      'high',
    ])
    // As Claude Code lists them: Ultrathink is a word in the prompt, no level.
    const claude = {
      ...agent,
      optionDescriptors: [
        {
          ...effort,
          options: [...effort.options, { id: 'ultrathink', label: 'U' }],
          promptInjectedValues: ['ultrathink'],
        },
      ],
    }
    expect(nextEffort(claude, 'max')).toBe('low')
    expect(hasEffort(claude, 'ultrathink')).toBe(false)
    // Levels only the newer list has; `low` is this model's own.
    expect(nextEffort(agent, 'default')).toBe('max')
    expect(nextEffort(agent, 'max')).toBe('low')
    expect(nextEffort({ id: 'x', label: 'X' }, 'default')).toBeNull()
  })

  it('goes one level up or down, round at the ends', () => {
    const walk = (option: ModelOption, from: string, step: 1 | -1, n = 5) => {
      const seen: (string | null)[] = []
      let level: string | null = from
      while (level && seen.length < n) {
        level = steppedEffort(option, level, step)
        seen.push(level)
      }
      return seen
    }
    const levels = [{ effort: 'low' }, { effort: 'medium' }, { effort: 'high' }]
    const router = { ...field, reasoningEfforts: levels }
    expect(walk(router, 'low', 1)).toEqual([
      'medium',
      'high',
      'low',
      'medium',
      'high',
    ])
    expect(walk(router, 'high', -1, 3)).toEqual(['medium', 'low', 'high'])
    const withOff = { ...router, supportsThinkingOff: true }
    expect(walk(withOff, 'low', -1, 2)).toEqual(['off', 'high'])

    // Default (High) is High.
    const known = {
      ...field,
      reasoningEfforts: [
        { effort: 'low' },
        { effort: 'medium' },
        { effort: 'high', default: true },
        { effort: 'max' },
      ],
    }
    expect(steppedEffort(known, 'default', 1)).toBe('max')
    expect(steppedEffort(known, 'default', -1)).toBe('medium')
    // A level the model doesn't have counts as Default.
    expect(steppedEffort(known, 'xhigh', -1)).toBe('medium')
    // Where nobody knows it, either key begins in the middle.
    expect(steppedEffort(withOff, 'default', 1)).toBe('medium')
    expect(steppedEffort(withOff, 'default', -1)).toBe('medium')

    // Persistent has a note: never gone to, but left from its place.
    const persistent = {
      ...field,
      reasoningEfforts: [...levels, { effort: 'persistent' }],
    }
    expect(steppedEffort(persistent, 'high', 1)).toBe('low')
    expect(steppedEffort(persistent, 'persistent', -1)).toBe('high')
    expect(steppedEffort(persistent, 'persistent', 1)).toBe('low')

    expect(steppedEffort({ id: 'x', label: 'X' }, 'default', 1)).toBeNull()
  })

  it('flips Fast where the model keeps it', () => {
    expect(toggledFast(field, { speed: 'standard' })).toEqual({ speed: 'fast' })
    const other = { id: 'ultracode', value: true }
    expect(
      toggledFast(agent, { speed: 'standard', modelOptions: [other] }),
    ).toEqual({ modelOptions: [other, { id: 'fastMode', value: false }] })
    expect(
      toggledFast(
        { ...agent, optionDescriptors: [effort] },
        { speed: 'standard' },
      ),
    ).toBeNull()
    // Codex lists its speeds.
    const tiers: ModelOption = {
      ...agent,
      optionDescriptors: [
        {
          id: 'serviceTier',
          label: 'Speed',
          type: 'select',
          options: [
            { id: 'default', label: 'Standard', isDefault: true },
            { id: 'priority', label: 'Fast' },
          ],
        },
      ],
    }
    const priority = [{ id: 'serviceTier', value: 'priority' }]
    expect(toggledFast(tiers, { speed: 'standard' })).toEqual({
      modelOptions: priority,
    })
    expect(
      toggledFast(tiers, { speed: 'standard', modelOptions: priority }),
    ).toEqual({ modelOptions: [{ id: 'serviceTier', value: 'default' }] })
    // Fast by itself, and a cheaper tier listed first.
    const [list] = tiers.optionDescriptors as [ProviderOptionDescriptor]
    const mixed = {
      ...tiers,
      optionDescriptors: [
        {
          ...list,
          options: [
            { id: 'flex', label: 'Flex' },
            { id: 'default', label: 'Standard' },
            { id: 'priority', label: 'Fast', isDefault: true },
          ],
        } as ProviderOptionDescriptor,
      ],
    }
    expect(toggledFast(mixed, { speed: 'standard' })).toEqual({
      modelOptions: [{ id: 'serviceTier', value: 'default' }],
    })
    expect(toggledFast(undefined, { speed: 'standard' })).toBeNull()
  })
})
