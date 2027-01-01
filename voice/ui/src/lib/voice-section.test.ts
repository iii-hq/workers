import { describe, expect, it } from 'vitest'
import type { SpeechSettings } from './speech-settings'
import type { SpeakResponse } from './types'
import {
  EMPTY_SPEED,
  languageRemovalBlock,
  modesNaming,
  PreviewRuns,
  SettingsReads,
  speedOnEdit,
  speedOnRead,
  speedOnSaved,
  withoutHeard,
  withSpeed,
} from './voice-section'
import { withoutLanguage } from './speech-settings'

const settings: SpeechSettings = {
  version: 7,
  speed: 1,
  default_language: 'de',
  languages: {
    en: { speak: 'english', transcribe: { final: 'scribe', cleanup: 'tidy' } },
    de: { speak: 'deutsch' },
    fr: {},
  },
  presets: { english: { chain: [{ model: 'edge' }] }, deutsch: { chain: [{ model: 'edge' }] } },
  cleanup: { tidy: { model: 'openai::gpt-5-mini' } },
  modes: [
    { match: { mac_app: 'com.apple.mail' }, language: 'de', output: 'paste' },
    { match: { url_host: 'mail.example.com' }, language: 'de', cleanup: 'tidy', output: 'send' },
    { match: { android_package: 'org.example' }, output: 'paste' },
  ],
}

describe('overlapping settings reads', () => {
  it('accepts a read only when it is not older than the one shown, so record and speed move together', () => {
    const reads = new SettingsReads()
    const first = reads.begin()
    const second = reads.begin()
    // The newer read finishes first; the older one arriving later is dropped.
    expect(reads.succeeded(second, 9).accept).toBe(true)
    expect(reads.succeeded(first, 8).accept).toBe(false)
    // The same version read again (a refresh) is still taken.
    expect(reads.succeeded(reads.begin(), 9).accept).toBe(true)
    expect(reads.succeeded(reads.begin(), 10).accept).toBe(true)
  })

  it('lets Refresh adopt a restored version and ignores reads started before it', () => {
    const reads = new SettingsReads()
    reads.succeeded(reads.begin(), 9)
    expect(reads.succeeded(reads.begin(), 4).accept).toBe(false)
    const late = reads.begin()
    const manual = reads.begin(true)
    expect(reads.succeeded(manual, 4).accept).toBe(true)
    expect(reads.succeeded(late, 10)).toEqual({ accept: false, clearError: false })
    expect(reads.failed(late)).toBe(false)
    expect(reads.succeeded(reads.begin(), 5).accept).toBe(true)
  })

  it('requires a fresh accepted read after a superseding manual refresh fails', () => {
    const reads = new SettingsReads()
    reads.succeeded(reads.begin(), 3, 'old')
    const afterSave = reads.begin()
    const refresh = reads.begin(true)
    expect(reads.failed(refresh)).toBe(true)
    expect(reads.succeeded(afterSave, 4, 'old').accept).toBe(false)
    expect(reads.covers(4, 'old')).toBe(false)
    reads.succeeded(reads.begin(), 5, 'old')
    expect(reads.covers(4, 'old')).toBe(true)
    expect(() => reads.succeeded(reads.begin(), 5, 'new')).toThrow('restarted')
    reads.succeeded(reads.begin(true), 5, 'new')
    expect(reads.covers(4, 'old')).toBe(false)
  })

  it('does not let a slow manual refresh replace a newer accepted read', () => {
    const reads = new SettingsReads()
    reads.succeeded(reads.begin(), 9)
    const manual = reads.begin(true)
    reads.succeeded(reads.begin(), 6)
    expect(reads.succeeded(manual, 4).accept).toBe(false)
  })

  it('takes the very first read whatever its version', () => {
    const reads = new SettingsReads()
    expect(reads.succeeded(reads.begin(), 0).accept).toBe(true)
  })

  it('shows a reload error even after a record is loaded', () => {
    const reads = new SettingsReads()
    expect(reads.succeeded(reads.begin(), 3)).toEqual({ accept: true, clearError: true })
    expect(reads.failed(reads.begin())).toBe(true)
  })

  it('lets neither an older error hide a newer success nor an older success clear a newer error', () => {
    const reads = new SettingsReads()
    const older = reads.begin()
    const newer = reads.begin()
    expect(reads.succeeded(newer, 4).clearError).toBe(true)
    expect(reads.failed(older)).toBe(false)

    const slow = reads.begin()
    const fast = reads.begin()
    expect(reads.failed(fast)).toBe(true)
    // The slow read succeeds after the newer one failed: the error stays.
    expect(reads.succeeded(slow, 4).clearError).toBe(false)
    // A read started after the failure clears it.
    expect(reads.succeeded(reads.begin(), 4).clearError).toBe(true)
  })
})

describe('preview runs', () => {
  const reply = (model: string): SpeakResponse => ({ model }) as SpeakResponse

  it('drops a reply from a run that was stopped or replaced', () => {
    const runs = new PreviewRuns()
    const first = runs.start('english')
    expect(runs.isCurrent(first)).toBe(true)
    runs.cancel()
    expect(runs.isCurrent(first)).toBe(false)

    const second = runs.start('english')
    const third = runs.start('english')
    expect(runs.isCurrent(second)).toBe(false)
    expect(runs.isCurrent(third)).toBe(true)
  })

  it('a restarted preview of the same preset keeps only the newer reply', () => {
    const runs = new PreviewRuns()
    let heard: Record<string, SpeakResponse> = { english: reply('old') }
    const first = runs.start('english')
    heard = withoutHeard(heard, 'english')
    runs.cancel() // Stop
    const second = runs.start('english')
    heard = withoutHeard(heard, 'english')
    // The second reply lands first, then the canceled one.
    if (runs.isCurrent(second)) heard = { ...heard, english: reply('new') }
    if (runs.isCurrent(first)) heard = { ...heard, english: reply('stale') }
    expect(heard.english.model).toBe('new')
  })

  it('removes only the named preset from what was heard', () => {
    const heard = { english: reply('a'), deutsch: reply('b') }
    expect(withoutHeard(heard, 'english')).toEqual({ deutsch: reply('b') })
    expect(withoutHeard(heard, 'none')).toBe(heard)
  })
})

describe('speed draft', () => {
  it('a clean field follows every accepted read, an edited one keeps its text', () => {
    const loaded = speedOnRead(EMPTY_SPEED, 1.25)
    expect(loaded).toEqual({ text: '1.25', dirty: false })
    expect(speedOnRead(loaded, 1.5).text).toBe('1.5')
    const edited = speedOnEdit('2')
    expect(speedOnRead(edited, 1.5)).toBe(edited)
  })

  it('a save clears the draft only when the field still holds what was saved', () => {
    const saving = speedOnEdit('1.5')
    expect(speedOnSaved(saving, '1.5')).toEqual({ text: '1.5', dirty: false })
    // Typed again while the save was in flight: the newer draft survives.
    const newer = speedOnEdit('1.75')
    expect(speedOnSaved(newer, '1.5')).toEqual({ text: '1.75', dirty: true })
    // And the reload after the save does not overwrite it.
    expect(speedOnRead(speedOnSaved(newer, '1.5'), 1.5).text).toBe('1.75')
  })
})

describe('record edits keep the rest of the record', () => {
  it('a new speed leaves languages, presets, clean-up and modes as they were', () => {
    const next = withSpeed(settings, 1.5)
    expect(next.speed).toBe(1.5)
    expect({ ...next, speed: settings.speed }).toEqual(settings)
  })

  it('removing a language keeps modes, clean-up and the other languages', () => {
    const next = withoutLanguage(settings, 'fr')
    expect(next.modes).toEqual(settings.modes)
    expect(next.cleanup).toEqual(settings.cleanup)
    expect(next.presets).toEqual(settings.presets)
    expect(next.languages.en).toEqual(settings.languages.en)
    expect(next.default_language).toBe('de')
  })
})

describe('language removal and dictation modes', () => {
  it('finds the modes naming a language by its exact key, as the worker does', () => {
    expect(modesNaming(settings, 'de')).toEqual([0, 1])
    expect(modesNaming(settings, 'en')).toEqual([])
    // The worker checks `languages.contains_key(mode.language)`: no case folding.
    expect(modesNaming(settings, 'DE')).toEqual([])
  })

  it('ignores modes that are not objects', () => {
    expect(modesNaming({ ...settings, modes: [null, 'de', ['de'], 3] }, 'de')).toEqual([])
  })

  it('blocks removing a language a mode uses, with the reason', () => {
    expect(languageRemovalBlock(settings, 'de')).toBe(
      '2 dictation modes use this language; change them first to remove it.',
    )
    expect(languageRemovalBlock({ ...settings, modes: settings.modes.slice(0, 1) }, 'de')).toBe(
      'A dictation mode uses this language; change that mode first to remove it.',
    )
    expect(languageRemovalBlock(settings, 'fr')).toBeNull()
    expect(languageRemovalBlock(settings, 'en')).toBeNull()
  })
})
