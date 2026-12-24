/**
 * What Preview reads when no text is typed: one short sentence in the
 * language a preset is used for, so a German voice is heard in German.
 */

import { languagesUsing, type RouterVoice, type SpeechSettings, voiceMatches } from './speech-settings'

export const ENGLISH_SENTENCE = 'Hello! This is how I read the answers to you.'

// The sentences of `voice::voices::sample` (voice/src/functions/voices.rs), by primary language.
const SENTENCES = new Map([
  ['en', ENGLISH_SENTENCE],
  ['pt', 'Olá! É assim que eu leio as respostas para você.'],
  ['es', '¡Hola! Así te leo las respuestas.'],
  ['fr', 'Bonjour ! Voici comment je vous lis les réponses.'],
  ['de', 'Hallo! So lese ich dir die Antworten vor.'],
  ['it', 'Ciao! Ecco come ti leggo le risposte.'],
  ['nl', 'Hallo! Zo lees ik je de antwoorden voor.'],
  ['pl', 'Cześć! Tak czytam ci odpowiedzi.'],
  ['ru', 'Привет! Вот так я читаю ответы.'],
  ['uk', 'Привіт! Ось так я читаю відповіді.'],
  ['tr', 'Merhaba! Yanıtları sana böyle okuyorum.'],
  ['zh', '你好！我就是这样为你朗读回答的。'],
  ['ja', 'こんにちは。回答はこのように読み上げます。'],
  ['ko', '안녕하세요! 답변을 이렇게 읽어 드려요.'],
  ['hi', 'नमस्ते! मैं आपको जवाब ऐसे पढ़कर सुनाऊँगा।'],
  ['ar', 'مرحبًا! هكذا أقرأ لك الإجابات.'],
])

const primary = (tag: string) => tag.split('-')[0].toLowerCase()

/** The one language of the first voice the worker tries, if the router lists exactly one. */
function voiceLanguage(settings: SpeechSettings, presetId: string, voices: readonly RouterVoice[]): string[] {
  const entry = settings.presets[presetId].chain.find(({ where }) => where !== 'device')
  const voice = entry?.voice && voices.find((v) => v.id === entry.voice && voiceMatches(v, entry.model))
  const spoken = new Set(voice ? voice.languages?.map(primary) : [])
  return spoken.size === 1 ? [...spoken] : []
}

/**
 * The languages assigned to the preset decide, the default language first;
 * a preset without any goes by its voice. English when neither names a
 * language there is a sentence for.
 */
export function previewSentence(settings: SpeechSettings, presetId: string, voices: readonly RouterVoice[]): string {
  const reads = languagesUsing(settings, presetId)
  const tags = reads.length > 0 ? reads : voiceLanguage(settings, presetId, voices)
  const first = tags.filter((tag) => tag === settings.default_language)
  for (const tag of [...first, ...tags]) {
    const sentence = SENTENCES.get(primary(tag))
    if (sentence) return sentence
  }
  return ENGLISH_SENTENCE
}
