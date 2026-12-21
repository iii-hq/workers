import { describe, expect, it } from 'vitest'
import { parseAgentOptions } from './acp-options'

const mode = {
  id: 'mode',
  name: 'Mode',
  description: 'How the agent asks',
  type: 'select',
  permission: true,
  value: 'plan',
  values: [
    { value: 'default', name: 'Default', description: 'Asks first' },
    { value: 'plan', name: 'Plan' },
  ],
}

describe('parseAgentOptions', () => {
  it('reads the view the worker answers', () => {
    expect(
      parseAgentOptions({
        rev: 3,
        options: [
          mode,
          { id: 'web', name: 'Web search', type: 'boolean', value: false },
        ],
        chosen: true,
        asks: true,
        auto_allow: false,
      }),
    ).toEqual({
      rev: 3,
      options: [
        {
          id: 'mode',
          name: 'Mode',
          description: 'How the agent asks',
          type: 'select',
          permission: true,
          value: 'plan',
          values: [
            { value: 'default', name: 'Default', description: 'Asks first' },
            { value: 'plan', name: 'Plan', description: null },
          ],
        },
        {
          id: 'web',
          name: 'Web search',
          description: null,
          type: 'boolean',
          permission: false,
          value: false,
          values: [],
        },
      ],
      chosen: true,
      asks: true,
      autoAllow: false,
    })
  })

  it('drops a row of an unknown type or with no id', () => {
    const view = parseAgentOptions({
      rev: 0,
      options: [
        mode,
        { ...mode, id: 'level', type: 'slider' },
        { ...mode, id: undefined },
        { ...mode, id: '' },
        null,
      ],
      chosen: false,
      asks: false,
      auto_allow: true,
    })
    expect(view?.options.map((option) => option.id)).toEqual(['mode'])
    expect(view?.autoAllow).toBe(true)
  })

  it('reads the level acp-client allows on its own', () => {
    const level = (auto_allow: unknown) =>
      parseAgentOptions({ rev: 0, options: [], auto_allow })?.autoAllow
    expect([true, 'edits', false, 'all', 1, undefined].map(level)).toEqual([
      true,
      'edits',
      false,
      false,
      false,
      false,
    ])
  })

  it('reads no view without a rev', () => {
    expect(parseAgentOptions({ options: [mode] })).toBeNull()
    expect(parseAgentOptions(null)).toBeNull()
    expect(parseAgentOptions('view')).toBeNull()
  })
})
