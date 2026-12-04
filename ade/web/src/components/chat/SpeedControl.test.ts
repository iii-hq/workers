import { describe, expect, it } from 'vitest'
import type { ModelOption } from '@/types/chat'
import {
  effectiveSpeed,
  speedLabel,
  speedOptionsFor,
  toggledSpeed,
} from './SpeedControl'

const FAST: ModelOption = {
  id: 'anthropic::claude-opus-5-5',
  label: 'claude opus 5.5',
  speeds: [{ speed: 'fast' }],
}
const PLAIN: ModelOption = { id: 'openai::gpt-5-nano', label: 'gpt-5 nano' }

describe('effectiveSpeed', () => {
  it('keeps a tier the model offers and falls back to standard otherwise', () => {
    expect(effectiveSpeed(FAST, 'fast')).toBe('fast')
    expect(effectiveSpeed(PLAIN, 'fast')).toBe('standard')
    expect(effectiveSpeed(undefined, 'fast')).toBe('standard')
    expect(effectiveSpeed(FAST, undefined)).toBe('standard')
    expect(effectiveSpeed(FAST, 'standard')).toBe('standard')
    expect(effectiveSpeed(FAST, 'ultrafast')).toBe('standard')
  })

  it('lists tiers and labels them', () => {
    expect(speedOptionsFor(FAST)).toEqual([{ speed: 'fast' }])
    expect(speedOptionsFor(PLAIN)).toEqual([])
    expect(speedLabel('fast')).toBe('Fast')
    expect(speedLabel('standard')).toBe('')
  })
})

describe('toggledSpeed', () => {
  it('flips Fast on a model that offers it and does nothing elsewhere', () => {
    expect(toggledSpeed(FAST, 'standard')).toBe('fast')
    expect(toggledSpeed(FAST, 'fast')).toBe('standard')
    expect(toggledSpeed(FAST, undefined)).toBe('fast')
    expect(toggledSpeed(PLAIN, 'standard')).toBeNull()
    expect(toggledSpeed(undefined, 'fast')).toBeNull()
  })
})
