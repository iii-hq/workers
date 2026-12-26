import { describe, expect, it } from 'vitest'
import type { ModelOption } from '@/types/chat'
import {
  chatFields,
  namesSpeed,
  parseNewChats,
  parseProjectNewChats,
  toSelection,
} from './new-chats'

const ASTRA: ModelOption = {
  id: 'openai-codex::astra',
  label: 'Astra',
  reasoningEfforts: [{ effort: 'low' }, { effort: 'persistent' }],
  speeds: [{ speed: 'fast' }],
}

describe('what new chats start on', () => {
  it('is null on a harness without it, and leaves out what it can’t read', () => {
    expect(parseNewChats({ descriptions: {} })).toBeNull()
    expect(parseNewChats(null)).toBeNull()
    expect(
      parseNewChats({
        new_chats: {
          default: {
            harness: 'iii',
            model: 'p::m',
            options: [{ id: 'effort', value: 'high' }, { id: 1 }, null],
          },
        },
      }),
    ).toEqual({
      default: {
        harness: 'iii',
        model: 'p::m',
        options: [{ id: 'effort', value: 'high' }],
      },
    })
  })

  it('of a project follows the global one unless it names a model', () => {
    const own = { harness: 'iii', model: 'p::m' }
    expect(parseProjectNewChats({ mode: 'set', default: own })).toEqual({
      mode: 'set',
      default: own,
    })
    for (const raw of [undefined, { mode: 'inherit' }])
      expect(parseProjectNewChats(raw)).toEqual({ mode: 'inherit' })
  })

  it('of a project that the harness can’t read is not taken for the global one', () => {
    const own = { harness: 'iii', model: 'p::m' }
    for (const raw of [
      null,
      'x',
      { mode: 'later' },
      { mode: 'set' },
      { mode: 'set', default: { harness: 'iii' } },
      { mode: 'set', default: { ...own, model: 'm' } },
      { mode: 'set', default: { ...own, model: 'p::' } },
      { mode: 'set', default: { ...own, options: [{ id: 'effort' }] } },
      { mode: 'set', default: { ...own, options: null } },
    ])
      expect(parseProjectNewChats(raw)).toEqual({ mode: 'set', default: null })
  })

  it('goes to a chat’s fields and back without a loss', () => {
    const chosen = { thinkingLevel: 'persistent', speed: 'fast' }
    const stored = toSelection('acp-codex', ASTRA, chosen)
    expect(stored).toEqual({
      harness: 'acp-codex',
      model: ASTRA.id,
      options: [
        { id: 'effort', value: 'persistent' },
        { id: 'fastMode', value: true },
      ],
    })
    expect(chatFields(stored.options)).toMatchObject(chosen)
    // The next chat, on another model, doesn’t start fast for it.
    expect(namesSpeed(stored.options)).toBe(true)
    expect(namesSpeed()).toBe(false)
    // Nothing chosen is nothing stored: the model's own, also a later one.
    expect(
      toSelection('iii', ASTRA, {
        thinkingLevel: 'default',
        speed: 'standard',
      }),
    ).toEqual({ harness: 'iii', model: ASTRA.id })
    expect(chatFields()).toEqual({
      thinkingLevel: 'default',
      speed: 'standard',
      modelOptions: [],
    })
  })

  it('keeps that Fast was turned off for an agent that has it on', () => {
    const option: ModelOption = {
      id: 'acp-x::m',
      label: 'M',
      optionDescriptors: [
        { id: 'fastMode', label: 'Fast', type: 'boolean', currentValue: true },
      ],
    }
    const off = [{ id: 'fastMode', value: false }]
    expect(
      toSelection('acp-x', option, {
        thinkingLevel: 'default',
        speed: 'standard',
        modelOptions: off,
      }).options,
    ).toEqual(off)
  })
})
