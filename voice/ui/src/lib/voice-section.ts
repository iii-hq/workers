/**
 * State rules for the Voices section that outlive one render: which settings
 * read wins when reads overlap, when a read's error shows, which preview
 * result still counts, and how the speed draft follows the record. Pure, so
 * the section stays thin and every transition is tested here.
 */

import type { SpeakResponse } from './types'
import type { Preset, SpeechSettings } from './speech-settings'

export class VoiceRestarted extends Error {}

/**
 * Orders overlapping `voice::settings::get` reads. Within one refresh cycle,
 * versions can only advance. Manual Refresh starts a new cycle in case
 * the worker restarted with a restored record. The record and the
 * speed draft take the same accepted read. An error shows only when no read
 * started after it has succeeded, and a success clears only errors of reads
 * started before it.
 */
export class SettingsReads {
  private started = 0
  private first = 0
  private accepted: number | null = null
  private instance?: string
  private lastSuccess = 0
  private lastError = 0

  /** A new read; pass its token to `succeeded` or `failed`. */
  begin(manual = false): number {
    this.started += 1
    if (manual) {
      this.first = this.started
      this.accepted = null
    }
    return this.started
  }

  /** `accept`: show this record (and sync the speed draft); `clearError`: drop the shown error. */
  succeeded(read: number, version: number, instance?: string): { accept: boolean; clearError: boolean } {
    if (read < this.first) return { accept: false, clearError: false }
    if (this.accepted !== null && this.instance !== instance) {
      throw new VoiceRestarted('Voice restarted. Press Refresh to review the restored settings.')
    }
    this.instance = instance
    const accept = this.accepted === null || version >= this.accepted
    if (accept) this.accepted = version
    this.lastSuccess = Math.max(this.lastSuccess, read)
    return { accept, clearError: read > this.lastError }
  }

  /** A result ignored after manual Refresh cannot confirm a save. */
  covers(minimum: number, instance?: string): boolean {
    return this.accepted !== null && this.accepted >= minimum && this.instance === instance
  }

  /** Whether this read's error should show. */
  failed(read: number): boolean {
    if (read < this.first || read < this.lastSuccess) return false
    this.lastError = Math.max(this.lastError, read)
    return true
  }
}

/** Match the worker's reachable chain before accepting any preview text. */
export function previewRoute(preset: Preset) {
  const workers = preset.chain.filter((entry) => entry.where !== 'device')
  const entries = preset.fallback === 'fail' ? workers.slice(0, 1) : workers
  if (!entries.length) return { attempts: 0, problem: 'Preview needs a voice the worker can play.' }
  for (const entry of entries) {
    const model = entry.model.trim()
    const at = model.indexOf('::')
    if (at < 1 || model.slice(0, at).trim().length !== at || !model.slice(at + 2).trim()) {
      return { attempts: 0, problem: 'Preview needs provider::model for every voice it can try. Edit the preset first.' }
    }
  }
  return { attempts: entries.length, problem: null }
}

/**
 * The latest preview run. Starting one or stopping playback makes every
 * earlier run stale, so a reply that arrives late is dropped instead of
 * overwriting what the newer run shows.
 */
export class PreviewRuns {
  private current = 0

  // A removal can finish after the user has started another preview.
  preset: string | null = null

  start(preset: string): number {
    this.preset = preset
    this.current += 1
    return this.current
  }

  cancel(): void {
    this.preset = null
    this.current += 1
  }

  isCurrent(run: number): boolean {
    return run === this.current
  }
}

/** What Preview last heard per preset, `id`'s entry dropped. */
export function withoutHeard(all: Record<string, SpeakResponse>, id: string): Record<string, SpeakResponse> {
  if (!(id in all)) return all
  const next = { ...all }
  delete next[id]
  return next
}

/** The speed field: its text, and whether it holds an edit the record does not have yet. */
export interface SpeedDraft {
  text: string
  dirty: boolean
}

export const EMPTY_SPEED: SpeedDraft = { text: '', dirty: false }

/** An accepted read: a clean field follows the record, an edit stays. */
export function speedOnRead(draft: SpeedDraft, speed: number): SpeedDraft {
  return draft.dirty ? draft : { text: String(speed), dirty: false }
}

export function speedOnEdit(text: string): SpeedDraft {
  return { text, dirty: true }
}

/** A saved speed: the field turns clean only if it still holds the text that was saved. */
export function speedOnSaved(draft: SpeedDraft, saved: string): SpeedDraft {
  return draft.text === saved ? { ...draft, dirty: false } : draft
}

/** The record with a new default speed, everything else as it was. */
export function withSpeed(settings: SpeechSettings, speed: number): SpeechSettings {
  return { ...settings, speed }
}

/**
 * The dictation modes (by index) that name `tag` as their language. The
 * worker matches a mode's language to a `languages` key exactly, so this
 * does too.
 */
export function modesNaming(settings: SpeechSettings, tag: string): number[] {
  const found: number[] = []
  settings.modes.forEach((mode, index) => {
    if (mode && typeof mode === 'object' && !Array.isArray(mode) && mode.language === tag) found.push(index)
  })
  return found
}

/** Why `tag` cannot be removed from this page, or `null`. */
export function languageRemovalBlock(settings: SpeechSettings, tag: string): string | null {
  const count = modesNaming(settings, tag).length
  if (count === 0) return null
  return count === 1
    ? 'A dictation mode uses this language; change that mode first to remove it.'
    : `${count} dictation modes use this language; change them first to remove it.`
}
