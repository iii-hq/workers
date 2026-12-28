// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import { savePinnedModels } from './pinned-models'
import {
  loadLastModel,
  loadLastThinkingLevel,
  saveLastModel,
  saveLastThinkingLevel,
} from './storage'

describe('the model a new chat starts on', () => {
  afterEach(() => {
    localStorage.clear()
    savePinnedModels([])
  })

  it('follows the last chat over the quick menu default slot', () => {
    savePinnedModels([{ id: 'anthropic::claude-opus', effort: 'high' }])
    saveLastModel('claude-code::opus')
    saveLastThinkingLevel('medium')

    expect(loadLastModel()).toBe('claude-code::opus')
    expect(loadLastThinkingLevel()).toBe('medium')
  })

  it('does not go on at a level that works by itself for days', () => {
    saveLastThinkingLevel('high')
    saveLastThinkingLevel('persistent')
    expect(loadLastThinkingLevel()).toBe('high')
    // Stored by a version that did not know.
    localStorage.setItem('iii-chat-last-thinking-level', 'persistent')
    expect(loadLastThinkingLevel()).toBeNull()
  })

  it('uses the default slot before any chat was started', () => {
    savePinnedModels([{ id: 'anthropic::claude-opus', effort: 'high' }])

    expect(loadLastModel()).toBe('anthropic::claude-opus')
    expect(loadLastThinkingLevel()).toBe('high')
  })

  it('uses the first favorite that is offered, with its own effort', () => {
    savePinnedModels([
      { id: 'away::one', effort: 'high' },
      { id: 'claude-code::opus', effort: 'max', harness: 'claude-code' },
      { id: 'here::two', effort: 'low', harness: 'iii' },
    ])
    const offered = new Set(['here::two', 'here::three', 'claude-code::opus'])

    expect(loadLastModel(offered)).toBe('here::two')
    expect(loadLastThinkingLevel(offered)).toBe('low')
    // Before the catalogue is known, and once the provider is back.
    expect(loadLastModel()).toBe('away::one')
    expect(loadLastModel(new Set([...offered, 'away::one']))).toBe('away::one')
    // None offered: the caller falls back to the catalogue.
    expect(loadLastModel(new Set(['here::three']))).toBeNull()
    expect(loadLastThinkingLevel(new Set(['here::three']))).toBeNull()
  })

  it('is unset with neither', () => {
    expect(loadLastModel()).toBeNull()
    expect(loadLastThinkingLevel()).toBeNull()
  })
})
