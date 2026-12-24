/**
 * The Voices section: the speech settings record every caller of
 * `voice::speak` reads. Presets name voices as chains of router models and
 * voices; each language reads with one preset; the default speed applies to
 * every call that names none. Every write goes through `voice::settings::*`
 * or `voice::presets::*` against the version this page read, so a change
 * made elsewhere meanwhile is refused instead of overwritten.
 */

import { ConfirmDialog, type Host, IconButton, ShadcnButton, ShadcnInput, StatusPanel } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Pencil, Plus, Square, Trash2, Volume2 } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { speak } from '../lib/client'
import { useBrowserPlayback } from '../lib/playback'
import { previewSentence } from '../lib/preview-sentence'
import { useRouterSpeechModels } from '../lib/router'
import { useSettingsChanged } from '../lib/settings-events'
import {
  chainSummary,
  existingLanguage,
  isLanguageTag,
  languageName,
  languagesUsing,
  type Preset,
  parseSpeed,
  presetName,
  type VoiceList,
  removePreset,
  routerVoices,
  SPEED_MAX,
  SPEED_MIN,
  type SpeechSettings,
  savePreset,
  saveSpeechSettings,
  speechSettings,
  withDefaultLanguage,
  withLanguage,
  withLanguagePreset,
  withoutLanguage,
} from '../lib/speech-settings'
import type { SpeakResponse } from '../lib/types'
import {
  EMPTY_SPEED,
  languageRemovalBlock,
  PreviewRuns,
  previewRoute,
  SettingsReads,
  type SpeedDraft,
  VoiceRestarted,
  speedOnEdit,
  speedOnRead,
  speedOnSaved,
  withoutHeard,
  withSpeed,
} from '../lib/voice-section'
import { StatusBadge } from '../ui/status'
import { OptionSelect } from '../ui/option-select'
import type { Notice } from './Overview'
import { Fact, Facts, LoadingRows, PanelEmpty, SectionCard } from './shared'
import { PresetEditor } from './PresetEditor'

/** The preset being edited, the record version it was opened at, and the ids taken then (checked while its save is in flight, when the record already holds it). */
type Editing = { id: string | null; preset: Preset; version: number; instance?: string; taken: string[] } | null

export function VoicesSection({
  host,
  onNotice,
  refreshSignal,
}: {
  host: Host
  onNotice: (notice: Notice) => void
  /** Changes when the page's Refresh is pressed. */
  refreshSignal: number
}) {
  const [settings, setSettings] = useState<SpeechSettings | null>(null)
  const [restartDetected, setRestartDetected] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [voices, setVoices] = useState<VoiceList>({ voices: [] })
  const [editing, setEditing] = useState<Editing>(null)
  const [removing, setRemoving] = useState<{ id: string; version: number; instance?: string } | null>(null)
  const [removingLanguage, setRemovingLanguage] = useState<{ tag: string; version: number; instance?: string } | null>(null)
  const [busy, setBusy] = useState(false)
  const [sample, setSample] = useState('')
  const [previewing, setPreviewing] = useState<string | null>(null)
  const [heard, setHeard] = useState<Record<string, SpeakResponse>>({})
  const [newLanguage, setNewLanguage] = useState('')
  const [speedDraft, setSpeedDraft] = useState<SpeedDraft>(EMPTY_SPEED)
  const lastFailure = useRef<string | null>(null)
  const reads = useRef(new SettingsReads())
  const previews = useRef(new PreviewRuns())
  const catalog = useRouterSpeechModels(host.iii, 'tts', true, refreshSignal)
  // A failed lookup cannot rule out a literal id containing "::".
  const models = catalog.error === null ? catalog.models : null
  const playback = useBrowserPlayback()
  const { stop } = playback

  const stopPreview = useCallback(() => {
    previews.current.cancel()
    setPreviewing(null)
    stop()
  }, [stop])

  const forgetPreset = useCallback((id: string) => {
    if (previews.current.preset === id) stopPreview()
    setHeard((all) => withoutHeard(all, id))
  }, [stopPreview])

  /** Read the record again; `false` (with the reason in `loadError`) when that failed. */
  const load = useCallback(async (minimum = 0, manual = false, instance?: string) => {
    const read = reads.current.begin(manual)
    try {
      const next = await speechSettings(host.iii)
      if (next.version < minimum) throw new Error('The saved revision is not available yet. Refresh to try again.')
      // The speed field follows the same accepted read as the record.
      const { accept, clearError } = reads.current.succeeded(read, next.version, next.worker_instance)
      if (accept) {
        if (manual) setRestartDetected(false)
        const active = previews.current.preset
        if (active !== null && !Object.hasOwn(next.presets, active)) forgetPreset(active)
        setSettings(next)
        setSpeedDraft((draft) => speedOnRead(draft, next.speed))
      }
      if (clearError) setLoadError(null)
      return minimum > 0 ? reads.current.covers(minimum, instance) : accept
    } catch (err) {
      if (err instanceof VoiceRestarted) setRestartDetected(true)
      if (reads.current.failed(read)) setLoadError(errorMessage(err))
      return false
    }
  }, [host, forgetPreset])

  useEffect(() => {
    void load(0, true)
  }, [load, refreshSignal])

  useEffect(() => {
    let current = true
    void routerVoices(host.iii).then((list) => { if (current) setVoices(list) })
    return () => { current = false }
  }, [host, refreshSignal])

  // A change made anywhere else (Settings, another tab, a device) shows here.
  const updatesUnavailable = useSettingsChanged(host, () => {
    void load()
  })

  // While a preset is open, a change elsewhere that leaves it as it was moves
  // the editor to the new version; one that changed it is pointed out.
  const editingPreset = editing && editing.id !== null ? (settings?.presets[editing.id] ?? null) : undefined
  const editingStale =
    editing !== null && settings !== null && (
      restartDetected || settings.worker_instance !== editing.instance || settings.version < editing.version ||
      (editingPreset !== undefined && JSON.stringify(editingPreset) !== JSON.stringify(editing.preset))
    )
  useEffect(() => {
    if (!editing || !settings || editingStale || settings.version <= editing.version) return
    setEditing({ ...editing, version: settings.version })
  }, [editing, settings, editingStale])

  // Every write reads the record again, also after a refused write, so the
  // page never edits a stale copy; the controls wait for that read.
  const write = async (work: Promise<{ version: number }>, done: string, onSuccess?: () => void) => {
    setBusy(true)
    onNotice(null)
    let failure: string | null = null
    lastFailure.current = null
    let minimum = 0
    try {
      minimum = (await work).version
      onSuccess?.()
    } catch (err) {
      failure = errorMessage(err)
      lastFailure.current = failure
    }
    const reloaded = await load(minimum, false, settings?.worker_instance)
    if (failure === null && reloaded) onNotice({ kind: 'success', text: done })
    else if (failure === null)
      onNotice({ kind: 'error', text: 'Saved, but reading the speech settings again failed; refresh the page.' })
    else
      onNotice({
        kind: 'error',
        text: reloaded ? failure : `${failure}; reading the speech settings again failed too.`,
      })
    setBusy(false)
    return failure === null
  }

  if (!settings) {
    return loadError ? (
      <StatusPanel variant="alert" headline="voice::settings::get failed" detail={loadError} />
    ) : (
      <LoadingRows rows={3} />
    )
  }

  const presetIds = Object.keys(settings.presets)
  const presetOptions = [
    { value: '', label: 'No preset', description: 'Read with the default language’s preset, if any' },
    ...presetIds.map((id) => ({ value: id, label: presetName(id, settings.presets[id]), description: id })),
  ]
  const languages = Object.keys(settings.languages)
  const speedValue = parseSpeed(speedDraft.text)
  // A failed read after the first still shows; the page keeps the record it has.
  const reloadFailed = loadError ? (
    <StatusPanel variant="alert" headline="voice::settings::get failed" detail={loadError} />
  ) : updatesUnavailable ? (
    <StatusPanel variant="alert" headline="Live updates unavailable" detail="Press Refresh to see changes made elsewhere." />
  ) : null

  const preview = (id: string) => {
    if (previewing === id && playback.state.phase !== 'idle' && playback.state.phase !== 'error') {
      stopPreview()
      return
    }
    const { attempts, problem } = previewRoute(settings.presets[id])
    if (problem) return
    const text = sample.trim() ? sample : previewSentence(settings, id, voices.voices)
    const run = previews.current.start(id)
    setPreviewing(id)
    void playback.play(async () => {
      setHeard((all) => withoutHeard(all, id))
      const reply = await speak(host.iii, {
        text, text_format: 'plain', preset: id, require_provider: true,
        if_speech_version: settings.version, if_instance: settings.worker_instance,
      }, attempts)
      // Stopped or restarted meanwhile: this reply no longer describes what plays.
      if (previews.current.isCurrent(run)) setHeard((all) => ({ ...all, [id]: reply }))
      return reply
    })
  }

  const saveRecord = (next: SpeechSettings, done: string, onSuccess?: () => void) =>
    write(saveSpeechSettings(host.iii, next), done, onSuccess)

  if (editing) {
    return (
      <>
        {reloadFailed}
        {catalog.error !== null ? (
          <StatusPanel variant="alert" headline="Could not load speech models" detail="Press Refresh to retry or type a model ID." />
        ) : null}
        <PresetEditor
          id={editing.id}
          preset={editing.preset}
          takenIds={busy ? editing.taken : presetIds}
          models={models}
          voices={voices}
          busy={busy}
          notice={
            restartDetected ? 'Voice restarted. Press Refresh, then cancel and reopen the editor.'
              : editingStale && !busy ? 'This preset changed elsewhere since it was opened; Cancel and edit it again.' : null
          }
          onCancel={() => setEditing(null)}
          onSave={(id, preset) =>
            void write(savePreset(host.iii, id, preset, editing.version, editing.instance), `${presetName(id, preset)} is saved.`, () =>
              setEditing(null),
            )
          }
        />
      </>
    )
  }

  return (
    <>
      {reloadFailed}
      <SectionCard
        title="Presets"
        description="Named voices. Each tries its voices in order through the router."
        actions={
          <ShadcnButton
            onClick={() => {
              stopPreview()
              setEditing({
                id: null,
                preset: { chain: [{ model: '' }], fallback: 'chain' },
                version: settings.version,
                instance: settings.worker_instance,
                taken: presetIds,
              })
            }}
          >
            <Plus /> New preset
          </ShadcnButton>
        }
      >
        {presetIds.length === 0 ? (
          <PanelEmpty
            title="No presets yet"
            description="Without presets, read aloud uses the configured engine as before."
          />
        ) : (
          <>
            <Facts>
              <Fact label="Preview text" hint="Preview sends this text to the preset’s providers in order until one reads it. They may charge your account. Without a text it sends a short sentence in the preset’s language, or in English when it has none for it." stack>
                <ShadcnInput
                  aria-label="Preview text"
                  value={sample}
                  placeholder="Your own text"
                  onChange={(event) => setSample(event.target.value)}
                />
              </Fact>
            </Facts>
            <ul className="voice-model-list" aria-label="Presets">
              {presetIds.map((id) => {
                const preset = settings.presets[id]
                const reads = languagesUsing(settings, id)
                const { problem } = previewRoute(preset)
                const playing =
                  previewing === id && (playback.state.phase === 'loading' || playback.state.phase === 'speaking')
                return (
                  <li key={id} className="voice-model-row">
                    <div className="voice-model-main">
                      <span className="voice-choice">
                        <span className="voice-row-label">{presetName(id, preset)}</span>
                        {reads.length > 0 ? (
                          <StatusBadge tone="ok">Reads {reads.map(languageName).join(', ')}</StatusBadge>
                        ) : null}
                        {preset.fallback === 'fail' ? <StatusBadge tone="off">Never falls back</StatusBadge> : null}
                      </span>
                      <span className="voice-row-hint">{chainSummary(preset)}</span>
                      {problem ? (
                        <span id={`voice-preview-${id}-problem`} className="voice-row-hint">{problem}</span>
                      ) : null}
                      {reads.length > 0 ? (
                        <span id={`voice-preset-${id}-in-use`} className="voice-row-hint">
                          Assign {reads.map(languageName).join(', ')} another preset to remove it.
                        </span>
                      ) : null}
                      <span className="voice-row-hint">
                        <span className="voice-mono">{id}</span>
                        {preset.tags ? ` · ${preset.tags.tag} before each ${preset.tags.placement}` : ''}
                      </span>
                      {heard[id]?.model ? (
                        <span className="voice-row-hint" role="status">
                          Preview read by {heard[id].model}
                          {heard[id].voice ? ` · ${heard[id].voice}` : ''}
                          {heard[id].fell_back ? ', after an earlier voice failed' : ''}
                        </span>
                      ) : null}
                      {previewing === id && playback.state.phase === 'error' ? (
                        <span className="voice-row-hint" role="alert">
                          {playback.state.message}
                        </span>
                      ) : null}
                    </div>
                    <div className="voice-model-actions">
                      <ShadcnButton
                        size="sm"
                        variant="secondary"
                        aria-label={`${playing ? 'Stop' : 'Preview'} ${presetName(id, preset)}`}
                        aria-describedby={problem && !playing ? `voice-preview-${id}-problem` : undefined}
                        disabled={!playing && problem !== null}
                        onClick={() => preview(id)}
                      >
                        {playing ? <Square /> : <Volume2 />}
                        {playing ? 'Stop' : 'Preview'}
                      </ShadcnButton>
                      <ShadcnButton
                        size="sm"
                        variant="ghost"
                        aria-label={`Edit ${presetName(id, preset)}`}
                        disabled={busy}
                        onClick={() => {
                          stopPreview()
                          setEditing({ id, preset, version: settings.version, instance: settings.worker_instance, taken: presetIds })
                        }}
                      >
                        <Pencil /> Edit
                      </ShadcnButton>
                      <ShadcnButton
                        size="sm"
                        variant="ghost"
                        className="voice-model-remove"
                        aria-label={`Remove ${presetName(id, preset)}`}
                        disabled={busy || reads.length > 0}
                        aria-describedby={reads.length > 0 ? `voice-preset-${id}-in-use` : undefined}
                        onClick={() => setRemoving({ id, version: settings.version, instance: settings.worker_instance })}
                      >
                        <Trash2 /> Remove
                      </ShadcnButton>
                    </div>
                  </li>
                )
              })}
            </ul>
          </>
        )}
      </SectionCard>

      <SectionCard title="Languages" description="The preset that reads each language. Text without one is detected.">
        {languages.length === 0 ? (
          <PanelEmpty title="No languages yet" description="Add a language to give it a preset." />
        ) : (
          <Facts>
            {languages.map((tag) => {
              const language = settings.languages[tag]
              const transcribe = language.transcribe
              const blocked = languageRemovalBlock(settings, tag)
              const blockedId = `voice-language-${tag}-in-use`
              return (
                <Fact
                  key={tag}
                  label={languageName(tag)}
                  hint={
                    <>
                      <span className="voice-mono">{tag}</span>
                      {' · '}
                      {transcribe ? `transcribed by ${transcribe.final}` : 'transcription model not set'}
                      {blocked ? (
                        <>
                          {' · '}
                          <span id={blockedId}>{blocked}</span>
                        </>
                      ) : null}
                    </>
                  }
                >
                  <span className="voice-choice">
                    <OptionSelect
                      aria-label={`Preset for ${languageName(tag)}`}
                      value={language.speak ?? ''}
                      options={presetOptions}
                      disabled={busy}
                      onChange={(id) =>
                        void saveRecord(
                          withLanguagePreset(settings, tag, id),
                          id
                            ? `${languageName(tag)} reads with ${presetName(id, settings.presets[id])}.`
                            : `${languageName(tag)} has no preset.`,
                        )
                      }
                    />
                    <IconButton
                      size="sm"
                      variant="ghost"
                      className="voice-model-remove"
                      label={`Remove ${languageName(tag)}`}
                      disabled={busy || blocked !== null}
                      aria-describedby={blocked ? blockedId : undefined}
                      onClick={() => setRemovingLanguage({ tag, version: settings.version, instance: settings.worker_instance })}
                    >
                      <Trash2 />
                    </IconButton>
                  </span>
                </Fact>
              )
            })}
          </Facts>
        )}
        <Facts>
          <Fact label="Add a language" hint="A BCP-47 tag such as en, de or pt-BR.">
            <form
              className="voice-inline-actions"
              onSubmit={(event) => {
                event.preventDefault()
                const tag = newLanguage.trim()
                if (!isLanguageTag(tag) || existingLanguage(settings, tag)) return
                void saveRecord(withLanguage(settings, tag), `${languageName(tag)} is added.`).then((saved) => {
                  if (saved) setNewLanguage((current) => current === newLanguage ? '' : current)
                })
              }}
            >
              <ShadcnInput
                className="voice-tag-input"
                aria-label="Language tag"
                value={newLanguage}
                onChange={(event) => setNewLanguage(event.target.value)}
                placeholder="de"
                autoComplete="off"
                spellCheck={false}
              />
              <ShadcnButton
                type="submit"
                variant="secondary"
                disabled={
                  busy || !isLanguageTag(newLanguage.trim()) || Boolean(existingLanguage(settings, newLanguage))
                }
              >
                <Plus /> Add
              </ShadcnButton>
            </form>
          </Fact>
          <Fact label="When the language is unclear" hint="The language assumed for text with no sign of its own.">
            <OptionSelect
              aria-label="Default language"
              value={settings.default_language ?? ''}
              options={[
                { value: '', label: 'Best guess', description: 'The language the text most likely is' },
                // Only a language with a preset of its own can read unclear text.
                ...languages
                  .filter((tag) => settings.languages[tag].speak || tag === settings.default_language)
                  .map((tag) => ({ value: tag, label: languageName(tag), description: tag })),
              ]}
              disabled={busy || languages.length === 0}
              onChange={(tag) =>
                void saveRecord(
                  withDefaultLanguage(settings, tag),
                  tag ? `Unclear text is read as ${languageName(tag)}.` : 'Unclear text is read as its best guess.',
                )
              }
            />
          </Fact>
        </Facts>
      </SectionCard>

      <SectionCard title="Defaults">
        <Facts>
          <Fact
            label="Speed"
            hint={`From ${SPEED_MIN} to ${SPEED_MAX}; 1 is each voice's own pace. For presets and router voices; a call may ask for its own.`}
          >
            <form
              className="voice-inline-actions"
              onSubmit={(event) => {
                event.preventDefault()
                if (!busy && speedValue !== null && speedValue !== settings.speed) {
                  const saved = speedDraft.text
                  // Release the submitted text before the reload, so a later
                  // revision can replace it. Keep edits made during the save.
                  void saveRecord(withSpeed(settings, speedValue), `Voices read at ${speedValue}×.`, () =>
                    setSpeedDraft((draft) => speedOnSaved(draft, saved)),
                  )
                }
              }}
            >
              <ShadcnInput
                className="voice-tag-input"
                aria-label="Default speed"
                type="number"
                inputMode="decimal"
                min={SPEED_MIN}
                max={SPEED_MAX}
                step="any"
                value={speedDraft.text}
                aria-invalid={speedValue === null || undefined}
                onChange={(event) => setSpeedDraft(speedOnEdit(event.target.value))}
              />
              <ShadcnButton
                type="submit"
                variant="secondary"
                disabled={busy || speedValue === null || speedValue === settings.speed}
              >
                Save
              </ShadcnButton>
            </form>
          </Fact>
          <Fact label="Clean-up profiles" hint="For dictation clients.">
            <span className="voice-row-value">
              {Object.keys(settings.cleanup).length > 0 ? `${Object.keys(settings.cleanup).length} set` : 'Not set'}
            </span>
          </Fact>
          <Fact label="Dictation modes" hint="Per app or site, for dictation clients.">
            <span className="voice-row-value">
              {settings.modes.length > 0 ? `${settings.modes.length} set` : 'Not set'}
            </span>
          </Fact>
          <Fact label="Version" hint="Raised by every change; devices refresh when it moves.">
            <span className="voice-mono voice-row-value">{settings.version}</span>
          </Fact>
        </Facts>
      </SectionCard>

      <ConfirmDialog
        open={removing?.version === settings.version && removing.instance === settings.worker_instance}
        onOpenChange={(open) => {
          if (!open) setRemoving(null)
        }}
        title={
          removing ? `Remove ${presetName(removing.id, settings.presets[removing.id] ?? { chain: [] })}?` : 'Remove preset?'
        }
        description="Callers that name this preset will get an error. This cannot be undone."
        confirmLabel="Remove"
        busyLabel="Removing…"
        tone="danger"
        onConfirm={async () => {
          if (!removing || removing.version !== settings.version || removing.instance !== settings.worker_instance) return
          const ok = await write(
            removePreset(host.iii, removing.id, removing.version, removing.instance),
            'The preset is removed.',
            () => forgetPreset(removing.id),
          )
          if (!ok) throw new Error(lastFailure.current ?? 'The preset was not removed.')
          setRemoving(null)
        }}
      />
      <ConfirmDialog
        open={removingLanguage?.version === settings.version && removingLanguage.instance === settings.worker_instance}
        onOpenChange={(open) => {
          if (!open) setRemovingLanguage(null)
        }}
        title={removingLanguage ? `Remove ${languageName(removingLanguage.tag)}?` : 'Remove language?'}
        description={
          removingLanguage && settings.languages[removingLanguage.tag]?.transcribe
            ? 'Its preset assignment and its transcription models go with it; this page cannot set those models again.'
            : 'Its preset assignment goes with it.'
        }
        confirmLabel="Remove"
        busyLabel="Removing…"
        tone="danger"
        onConfirm={async () => {
          if (!removingLanguage || removingLanguage.version !== settings.version || removingLanguage.instance !== settings.worker_instance) return
          const { tag } = removingLanguage
          const blocked = languageRemovalBlock(settings, tag)
          if (blocked) throw new Error(blocked)
          const ok = await saveRecord(withoutLanguage(settings, tag), `${languageName(tag)} is removed.`)
          if (!ok) throw new Error(lastFailure.current ?? 'The language was not removed.')
          setRemovingLanguage(null)
        }}
      />
    </>
  )
}
