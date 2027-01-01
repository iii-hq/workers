import { describe, expect, it } from 'vitest'
import { ENGLISH_SENTENCE, previewSentence } from './preview-sentence'
import type { ChainEntry, RouterVoice, SpeechSettings } from './speech-settings'

const GERMAN = 'Hallo! So lese ich dir die Antworten vor.'
const FRENCH = 'Bonjour ! Voici comment je vous lis les réponses.'

/** The sentence of preset `p`, which reads `reads`. */
function sentence(
  reads: string[],
  { chain = [{ model: 'demo::m', voice: 'v' }], voices = [], fallback }: {
    chain?: ChainEntry[]; voices?: RouterVoice[]; fallback?: string
  } = {},
) {
  const languages: SpeechSettings['languages'] = { en: { speak: 'other' } }
  for (const tag of reads) languages[tag] = { speak: 'p' }
  const settings: SpeechSettings = {
    version: 1, speed: 1, default_language: fallback, languages, presets: { p: { chain } }, cleanup: {}, modes: [],
  }
  return previewSentence(settings, 'p', voices)
}
const voice = (languages?: string[], id = 'v'): RouterVoice => ({ provider: 'demo', model: 'm', id, name: id, languages })

describe('the preview sentence of a preset', () => {
  it('is in the language the preset reads, whatever its region or case', () => {
    for (const tag of ['de', 'de-CH', 'DE-at']) expect(sentence([tag])).toBe(GERMAN)
    expect(sentence(['en-GB'])).toBe(ENGLISH_SENTENCE)
  })

  it('takes the default language among several, else the first that has a sentence', () => {
    expect(sentence(['de', 'fr'], { fallback: 'fr' })).toBe(FRENCH)
    expect(sentence(['de', 'fr'], { fallback: 'en' })).toBe(GERMAN)
    expect(sentence(['de', 'fr'])).toBe(GERMAN)
    expect(sentence(['cy', 'fr'], { fallback: 'cy' })).toBe(FRENCH)
  })

  it('goes by the assigned language, not by the voice', () => {
    expect(sentence(['fr'], { voices: [voice(['de-DE'])] })).toBe(FRENCH)
    expect(sentence(['cy'], { voices: [voice(['de-DE'])] })).toBe(ENGLISH_SENTENCE)
  })

  it('goes by the voice when no language is assigned and the voice has just one', () => {
    expect(sentence([], { voices: [voice(['de-DE'])] })).toBe(GERMAN)
    expect(sentence([], { voices: [voice(['de-DE', 'de'])] })).toBe(GERMAN)
    const chain = [{ model: 'say', voice: 'x', where: 'device' as const }, { model: 'demo::m', voice: 'v' }]
    expect(sentence([], { chain, voices: [voice(['fr'], 'x'), voice(['de'])] })).toBe(GERMAN)
  })

  it('is English when nothing names one language', () => {
    for (const voices of [[], [voice()], [voice([])], [voice(['de', 'en'])], [voice(['de'], 'another')], [voice(['constructor'])]]) {
      expect(sentence([], { voices })).toBe(ENGLISH_SENTENCE)
    }
    expect(sentence([], { chain: [{ model: 'demo::m' }], voices: [voice(['de'])] })).toBe(ENGLISH_SENTENCE)
    expect(sentence([], { fallback: 'de' })).toBe(ENGLISH_SENTENCE)
  })
})
