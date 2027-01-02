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
        mode_follows: true,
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
      modeFollows: true,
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
    // An older acp-client doesn't say.
    expect(view?.modeFollows).toBe(false)
    expect(view?.modeSays).toBeUndefined()
  })

  it('reads what the permission modes mean for the agent', () => {
    const says = 'Codex asks before it changes other files.'
    const view = parseAgentOptions({
      rev: 0,
      options: [],
      mode_says: { manual: says },
    })
    expect(view?.modeSays).toEqual({ manual: says })
  })

  it('reads the level acp-client allows on its own', () => {
    const level = (auto_allow: unknown, auto_allow_level?: unknown) =>
      parseAgentOptions({ rev: 0, options: [], auto_allow, auto_allow_level })
        ?.autoAllow
    expect(level(true, true)).toBe(true)
    expect(level(true, 'edits')).toBe('edits')
    expect(level(false, 'chat')).toBe('chat')
    expect(level(true, 'chat')).toBe('chat')
    expect(level(false, false)).toBe(false)
    // An older acp-client sends the boolean alone.
    expect(
      [true, false, 'edits', 'all', 1, undefined].map((v) => level(v)),
    ).toEqual([true, false, false, false, false, false])
    expect(level(true, 'all')).toBe(true)
  })

  it('reads no view without a rev', () => {
    expect(parseAgentOptions({ options: [mode] })).toBeNull()
    expect(parseAgentOptions(null)).toBeNull()
    expect(parseAgentOptions('view')).toBeNull()
  })
})
