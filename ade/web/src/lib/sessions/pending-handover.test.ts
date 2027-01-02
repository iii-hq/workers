import { describe, expect, it } from 'vitest'
import {
  choiceOf,
  handoverChoiceFields,
  parsePendingHandover,
  pendingHandoverOf,
  returningToIii,
} from './pending-handover'

const stored = {
  harness: 'acp-opencode',
  name: 'OpenCode',
  model: 'opencode::big-pickle',
  thinking_level: 'high',
  speed: 'fast',
  model_options: [{ id: 'thinking', value: true }, { id: 3 }],
  picked_at: 1,
}

describe('the agent picked for the next message', () => {
  it('says what changes about what is asked, and what needs a yes', () => {
    const needs_yes = { id: 'yes_1', sentence: 'It may ask less.' }
    const pick = parsePendingHandover({
      ...stored,
      permissions: 'It may ask less.',
      needs_yes,
    })
    expect(pick).toMatchObject({
      permissions: 'It may ask less.',
      question: needs_yes,
    })
    // Only the model and its options belong to the pick.
    const again = pick && choiceOf(pick)
    expect(again && handoverChoiceFields(again)).toEqual({
      model: 'opencode::big-pickle',
      thinking_level: 'high',
      speed: 'fast',
      model_options: [{ id: 'thinking', value: true }],
    })
    for (const other of [null, 'yes_1', { id: 'yes_1' }, { sentence: 'x' }])
      expect(
        parsePendingHandover({ ...stored, needs_yes: other }),
      ).not.toHaveProperty('question')
  })

  it('is read from the chat with all that was picked for it', () => {
    const pick = parsePendingHandover(stored)
    expect(pick).toEqual({
      harness: 'acp-opencode',
      name: 'OpenCode',
      model: 'opencode::big-pickle',
      thinkingLevel: 'high',
      speed: 'fast',
      modelOptions: [{ id: 'thinking', value: true }],
    })
    // And goes back under the same names.
    expect(pick && handoverChoiceFields(pick)).toEqual({
      model: 'opencode::big-pickle',
      thinking_level: 'high',
      speed: 'fast',
      model_options: [{ id: 'thinking', value: true }],
    })
  })

  it('has the new agent’s defaults where nothing was picked', () => {
    const pick = parsePendingHandover({ harness: 'acp-opencode' })
    expect(pick).toEqual({
      harness: 'acp-opencode',
      model: null,
      thinkingLevel: 'default',
      speed: 'standard',
    })
    expect(pick && handoverChoiceFields(pick)).toEqual({})
  })

  it('uses the last iii settings before the engine default without changing the pick', () => {
    const pick = parsePendingHandover({ harness: 'iii' })
    if (!pick) throw new Error('missing pick')
    const past = [
      { harness: 'iii', model: 'a::old' },
      {
        harness: 'iii',
        model: 'a::last',
        thinking_level: 'high',
        speed: 'fast',
      },
      { harness: 'codex', model: 'a::other' },
    ]
    const fallback = { model: 'a::default', thinking_level: 'low' }
    expect(returningToIii(pick, past, fallback)).toMatchObject({
      model: 'a::last',
      thinkingLevel: 'high',
      speed: 'fast',
    })
    expect(returningToIii(pick, [], fallback)).toMatchObject({
      model: 'a::default',
      thinkingLevel: 'low',
      speed: 'standard',
    })
    expect(
      returningToIii({ ...pick, model: 'a::picked' }, past, fallback).model,
    ).toBe('a::picked')
    expect(returningToIii(pick, [], null).model).toBeNull()
    expect(handoverChoiceFields(choiceOf(pick))).toEqual({})
  })

  it('is none when it can’t be read, or names the agent that has the chat', () => {
    for (const value of [undefined, null, 'acp-opencode', {}, { harness: ' ' }])
      expect(parsePendingHandover(value)).toBeNull()
    const sessionMetadata = { pending_handover: stored }
    const of = (harness?: string) =>
      pendingHandoverOf({ harness, sessionMetadata })?.harness
    expect(of('acp-codex')).toBe('acp-opencode')
    expect(of()).toBe('acp-opencode')
    expect(of('acp-opencode')).toBeUndefined()
    expect(pendingHandoverOf({ harness: 'acp-codex' })).toBeNull()
  })
})
