import { describe, expect, it, vi } from 'vitest'
import type { ExtensionIii } from '@iii-dev/console-ui'
import {
  chainSummary,
  cleanPreset,
  isLanguageTag,
  languagesUsing,
  existingLanguage,
  moveItem,
  providerOf,
  parseSpeed,
  presetIdFrom,
  presetProblem,
  routerVoices,
  savePreset,
  saveSpeechSettings,
  removePreset,
  type SpeechSettings,
  voiceOptions,
  withDefaultLanguage,
  withLanguage,
  withLanguagePreset,
  withoutLanguage,
} from './speech-settings'

const settings: SpeechSettings = {
  version: 4,
  speed: 1,
  default_language: 'de',
  languages: { en: { speak: 'english' }, de: { speak: 'deutsch', transcribe: { final: 'scribe' } } },
  presets: {
    english: {
      label: 'English',
      chain: [
        { model: 'edge::edge', voice: 'Andrew' },
        { model: 'say', where: 'device' },
      ],
    },
    deutsch: { chain: [{ model: 'elevenlabs::eleven_v3' }], fallback: 'fail' },
  },
  cleanup: {},
  modes: [],
}

const voices = [
  { provider: 'edge', model: 'edge', id: 'Andrew', name: 'Andrew', gender: 'male', languages: ['en-US'] },
  { provider: 'edge', model: 'edge', id: 'Katja', name: 'Katja', languages: ['de-DE'] },
  { provider: 'elevenlabs', model: 'eleven_v3', id: 'v1', name: 'Rachel' },
  { provider: 'elevenlabs', id: 'v2', name: 'Any model' },
]

describe('speech settings edits', () => {
  it('assigns and clears a language preset without touching the rest', () => {
    const next = withLanguagePreset(settings, 'de', 'english')
    expect(next.languages.de).toEqual({ speak: 'english', transcribe: { final: 'scribe' } })
    expect(withLanguagePreset(next, 'de', '').languages.de).toEqual({ transcribe: { final: 'scribe' } })
    expect(settings.languages.de.speak).toBe('deutsch')
  })

  it('adds and removes languages, and the default goes with its language', () => {
    expect(withLanguage(settings, 'fr').languages.fr).toEqual({})
    expect(withLanguage(settings, 'en')).toBe(settings)
    expect(withLanguage(settings, 'EN')).toBe(settings)
    expect(existingLanguage(settings, 'De')).toBe('de')
    expect(existingLanguage(settings, 'fr')).toBeUndefined()
    const without = withoutLanguage(settings, 'de')
    expect(Object.keys(without.languages)).toEqual(['en'])
    expect(without.default_language).toBeUndefined()
    expect(withDefaultLanguage(settings, '').default_language).toBeUndefined()
    expect(withDefaultLanguage(settings, 'en').default_language).toBe('en')
  })

  it('lists the languages a preset reads', () => {
    expect(languagesUsing(settings, 'english')).toEqual(['en'])
    expect(languagesUsing(settings, 'none')).toEqual([])
  })

  it('reads speeds only inside the range', () => {
    expect(parseSpeed('1.25')).toBe(1.25)
    expect(parseSpeed('0.2')).toBeNull()
    expect(parseSpeed('5')).toBeNull()
    expect(parseSpeed('fast')).toBeNull()
  })

  it('checks language tags', () => {
    expect(isLanguageTag('de-CH')).toBe(true)
    expect(isLanguageTag('en')).toBe(true)
    expect(isLanguageTag('english!')).toBe(false)
    expect(isLanguageTag('')).toBe(false)
    expect(isLanguageTag(`en-${'abcdefgh-'.repeat(4)}x`)).toBe(false)
    // One-letter primary subtags, such as private use, are what the worker accepts too.
    expect(isLanguageTag('x-local')).toBe(true)
    expect(isLanguageTag('i-klingon')).toBe(true)
    expect(isLanguageTag('1x')).toBe(false)
    expect(isLanguageTag('en--US')).toBe(false)
    expect(isLanguageTag('abcdefghi')).toBe(false)
  })
})

describe('presets', () => {
  it('makes a unique id from a name', () => {
    expect(presetIdFrom('Morning briefing (DE)', [])).toBe('morning-briefing-de')
    expect(presetIdFrom('Énglish', ['english'])).toBe('english-2')
    expect(presetIdFrom('!!!', [])).toBe('preset')
  })

  it('names the provider of a model', () => {
    expect(providerOf('elevenlabs::eleven_v3')).toBe('elevenlabs')
    expect(providerOf('say')).toBe('')
  })

  it('summarises a chain', () => {
    expect(chainSummary(settings.presets.english)).toBe('edge::edge · Andrew → say (device)')
  })

  it('moves entries within the chain only', () => {
    const chain = settings.presets.english.chain
    expect(moveItem(chain, 1, -1).map((e) => e.model)).toEqual(['say', 'edge::edge'])
    expect(moveItem(chain, 0, -1).map((e) => e.model)).toEqual(['edge::edge', 'say'])
  })

  it('saves trimmed presets and keeps provider settings', () => {
    expect(
      cleanPreset({
        label: '  ',
        chain: [{ model: ' edge::edge ', voice: ' ', settings: { stability: 1 } }],
        tags: { tag: ' ', placement: 'clause' },
      }),
    ).toEqual({ chain: [{ model: 'edge::edge', settings: { stability: 1 } }], fallback: 'chain' })
  })

  it('names what keeps a draft from saving', () => {
    expect(presetProblem('ok', { chain: [{ model: 'm' }] })).toBeNull()
    expect(presetProblem('has space', { chain: [{ model: 'm' }] })).toContain('id')
    expect(presetProblem('ok', { chain: [] })).toContain('at least one')
    expect(presetProblem('ok', { chain: [{ model: ' ' }] })).toContain('model')
    expect(presetProblem('ok', { chain: [{ model: 'm' }], tags: { tag: ' ', placement: 'clause' } })).toContain(
      'No tag',
    )
  })

  it('keeps the worker instance outside stored settings and binds every edit to it', async () => {
    const call = vi.fn().mockResolvedValue({ version: 5 })
    const iii = { call } as unknown as ExtensionIii
    await saveSpeechSettings(iii, { ...settings, worker_instance: 'boot' })
    await savePreset(iii, 'english', settings.presets.english, 4, 'boot')
    await removePreset(iii, 'english', 4, 'boot')
    expect(call.mock.calls[0][1].settings).toStrictEqual(settings)
    for (const [, request] of call.mock.calls) {
      expect(request).toMatchObject({ if_version: 4, if_instance: 'boot' })
    }
  })

  it('requires a provider for nonempty settings on a rendered entry', () => {
    const entry = { model: 'tts', settings: { stability: 1 } }
    expect(presetProblem('a', { chain: [entry] })).toContain('provider::model')
    expect(presetProblem('a', { chain: [{ ...entry, model: 'p::tts' }] })).toBeNull()
  })

  it('writes a preset against the version it read', async () => {
    const call = vi.fn().mockResolvedValue({ version: 5 })
    await savePreset({ call } as unknown as ExtensionIii, 'english', settings.presets.english, 4)
    expect(call).toHaveBeenCalledWith('voice::presets::set', {
      id: 'english',
      preset: settings.presets.english,
      if_version: 4,
    })
  })
})

describe('router voices', () => {
  it('offers the voices of the entry model, its current voice and the provider default', () => {
    expect(voiceOptions(voices, 'edge::edge', '').map((o) => o.value)).toEqual(['', 'Andrew', 'Katja'])
    expect(voiceOptions(voices, 'eleven_v3', 'custom').map((o) => o.value)).toEqual(['', 'v1', 'custom'])
    // A voice tied to no model belongs to every model of its provider, when the provider is named.
    expect(voiceOptions(voices, 'elevenlabs::eleven_v3', '').map((o) => o.value)).toEqual(['', 'v1', 'v2'])
    // A named provider only gets its own voices, even when another provider has a model of that name.
    const literal = [{ provider: 'local', model: 'odd::id', name: 'A', id: 'A' }]
    expect(voiceOptions(literal, 'local::odd::id', '').map((o) => o.value)).toEqual(['', 'A'])
    expect(voiceOptions(literal, 'odd::id', '').map((o) => o.value)).toEqual([''])
    const shared = [...voices, { provider: 'other', model: 'edge', id: 'X', name: 'X' }]
    expect(voiceOptions(shared, 'edge::edge', '').map((o) => o.value)).toEqual(['', 'Andrew', 'Katja'])
    expect(voiceOptions(voices, 'edge::edge', '')[1].description).toBe('male · en-US')
  })

  it('reads either reply shape and says when the router has no voice list', async () => {
    const list = vi.fn().mockResolvedValue(voices)
    expect((await routerVoices({ call: list } as unknown as ExtensionIii)).voices).toHaveLength(4)
    const wrapped = vi.fn().mockResolvedValue({ voices: voices.slice(0, 1) })
    expect((await routerVoices({ call: wrapped } as unknown as ExtensionIii)).voices).toHaveLength(1)
    const missing = vi.fn().mockRejectedValue(new Error('function_not_found'))
    expect((await routerVoices({ call: missing } as unknown as ExtensionIii)).notice).toContain('no voice list')
    const failed = vi.fn().mockRejectedValue(new Error('offline'))
    expect((await routerVoices({ call: failed } as unknown as ExtensionIii)).notice).toContain('Refresh')
    for (const part of [{ more: ['edge'] }, { errors: [{ provider: 'edge' }] }]) {
      const call = vi.fn().mockResolvedValue({ voices, ...part })
      const result = await routerVoices({ call } as unknown as ExtensionIii)
      expect(result.voices).toEqual(voices)
      expect(result.notice).toContain('missing')
    }
  })
})

describe('language tag syntax', () => {
  it.each([
    'en-x', 'en-a', 'de-U', 'en-a-b-abc', 'x', 'en-a-abc-A-def', 'en-12', 'en-1234-US',
    'en-US-Latn', 'en-419-GB', 'en-abc-def-ghi-jkl', 'i-madeup', 'x-toolonggg', 'de-1901-1901', 'sl-rozaj-ROZAJ',
  ])('rejects %s', (tag) => {
    expect(isLanguageTag(tag)).toBe(false)
  })
  it.each([
    'en-US', 'en-001', 'zh-cmn-Hans-CN', 'sgn-BE-FR', 'de-1901',
    'en-x-custom', 'en-u-ca-gregory', 'x-a', 'i-klingon', 'en-x-a-x',
  ])('accepts %s', (tag) => {
    expect(isLanguageTag(tag)).toBe(true)
  })
})
