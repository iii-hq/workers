import { describe, expect, it } from 'vitest'
import { modelProvider, settingsFate } from './provider-settings'
import type { RouterSpeechModel } from './types'

const models: RouterSpeechModel[] = [
  { provider: 'elevenlabs', id: 'eleven_v3' },
  { provider: 'openai', id: 'tts-1' },
  { provider: 'azure', id: 'tts-1' },
  { provider: 'edge', id: 'edge' },
  { provider: 'local', id: 'odd::id' },
]
const settings = { stability: 0.5 }

describe('the provider a model goes to', () => {
  it('reads a named provider, and a bare id only when one provider lists it', () => {
    expect(modelProvider(' elevenlabs::eleven_v3 ', models)).toBe('elevenlabs')
    // A named provider the list does not know may still be registered with the router.
    expect(modelProvider('newcomer::voice', models)).toBe('newcomer')
    expect(modelProvider('newcomer::voice', null)).toBeNull()
    expect(modelProvider('eleven_v3', models)).toBe('elevenlabs')
    expect(modelProvider('tts-1', models)).toBeNull()
    expect(modelProvider('say', models)).toBeNull()
    expect(modelProvider('eleven_v3', null)).toBeNull()
    expect(modelProvider('', models)).toBeNull()
  })

  it('asks when a registered prefix could override a literal catalog id', () => {
    expect(modelProvider('odd::id', models)).toBeNull()
    expect(settingsFate({ model: 'local::m', settings }, { model: 'odd::id', settings }, models)).toBe('unresolved')
    expect(modelProvider('odd::id', [...models, { provider: 'odd', id: 'm' }])).toBe('odd')
  })
})

describe('provider settings across a model change', () => {
  it('keeps them for the same model, even when the router cannot tell its provider', () => {
    const entry = { model: 'tts-1', settings }
    expect(settingsFate({ ...entry, model: ' tts-1 ' }, entry, models)).toBe('keep')
    expect(settingsFate(entry, entry, null)).toBe('keep')
  })

  it('keeps them when a bare id is named with the provider that alone serves it, and back', () => {
    expect(settingsFate({ model: 'eleven_v3', settings }, { model: 'elevenlabs::eleven_v3', settings }, models)).toBe(
      'keep',
    )
    expect(settingsFate({ model: 'elevenlabs::eleven_v3', settings }, { model: 'eleven_v3', settings }, models)).toBe(
      'keep',
    )
  })

  it('drops them when another provider serves the new model', () => {
    expect(settingsFate({ model: 'edge::edge', settings }, { model: 'eleven_v3', settings }, models)).toBe('drop')
    expect(settingsFate({ model: 'edge', settings }, { model: 'elevenlabs::eleven_v3', settings }, models)).toBe(
      'drop',
    )
  })

  it('asks when either provider is unknown or ambiguous, and holds the answer for that model only', () => {
    const original = { model: 'tts-1', settings }
    expect(settingsFate({ model: 'openai::tts-1', settings }, original, models)).toBe('unresolved')
    expect(settingsFate({ model: 'say', settings }, { model: 'edge::edge', settings }, models)).toBe('unresolved')
    // Not loaded yet: a bare id is unknown, never assumed.
    expect(settingsFate({ model: 'eleven_v3', settings }, { model: 'elevenlabs::eleven_v3', settings }, null)).toBe(
      'unresolved',
    )
    const choice = { model: 'openai::tts-1', keep: true }
    expect(settingsFate({ model: 'openai::tts-1', settings }, original, models, choice)).toBe('keep')
    expect(settingsFate({ model: 'openai::tts-1', settings }, original, models, { ...choice, keep: false })).toBe(
      'drop',
    )
    expect(settingsFate({ model: 'azure::tts-1', settings }, original, models, choice)).toBe('unresolved')
  })

  it('has nothing to decide for an entry without settings or a new entry', () => {
    expect(settingsFate({ model: 'edge::edge' }, { model: 'eleven_v3' }, models)).toBe('none')
    expect(settingsFate({ model: 'edge::edge', settings: {} }, { model: 'eleven_v3', settings: {} }, models)).toBe(
      'none',
    )
    expect(settingsFate({ model: 'edge::edge', settings }, undefined, models)).toBe('keep')
  })
})
