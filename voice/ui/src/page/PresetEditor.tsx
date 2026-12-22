/**
 * One preset's editor: its name, the voices it tries in order (each a
 * router model and one of its voices, or a device-only entry), what a
 * failure means, and an optional direction tag. The model is typed, with the
 * router's text-to-speech models offered as suggestions, so a model the
 * router resolves but does not list, or one only a device has, still fits.
 * A voice is picked from `router::voices::list` when it lists voices for the
 * model, and typed otherwise. Provider settings an entry already carries are
 * kept while the router would send it to the same provider, dropped when it
 * would go to another, and held until the person decides when the router's
 * models cannot tell (see `provider-settings`).
 */

import { IconButton, ShadcnButton, ShadcnInput } from '@iii-dev/console-ui'
import { ArrowDown, ArrowUp, Plus, X } from '@iii-workers/icons'
import { useId, useRef, useState } from 'react'
import { type SettingsChoice, type SettingsFate, settingsFate } from '../lib/provider-settings'
import { routerModelOptions } from '../lib/router'
import {
  type ChainEntry,
  cleanPreset,
  moveItem,
  type Preset,
  presetIdFrom,
  presetProblem,
  type RouterVoice,
  voiceMatches,
  voiceOptions,
} from '../lib/speech-settings'
import type { RouterSpeechModel } from '../lib/types'
import { OptionSelect } from '../ui/option-select'
import { ChainSettingsNote } from './ChainSettingsNote'
import { Fact, Facts, SectionCard } from './shared'

const PLACES = [
  { value: '', label: 'Engine or device', description: 'Rendered wherever the model runs' },
  { value: 'engine', label: 'Engine only', description: 'Always rendered through the router' },
  { value: 'device', label: 'Device only', description: 'Only a client with the model renders it' },
]

const FALLBACKS = [
  { value: 'chain', label: 'Try the next voice', description: 'A failed voice hands over to the next one' },
  { value: 'fail', label: 'Fail the call', description: 'Never read with another voice' },
]

const PLACEMENTS = [
  { value: '', label: 'No tag' },
  { value: 'sentence', label: 'Before each sentence' },
  { value: 'clause', label: 'Before each clause' },
]

/**
 * A chain entry with a key that follows it when it moves, the entry as it was
 * opened, and what the person chose for its settings when the router could
 * not tell the provider.
 */
interface Row {
  key: number
  entry: ChainEntry
  original?: ChainEntry
  choice?: SettingsChoice
}

/** The entry as it is saved: provider settings stay only while the provider does. */
function settled(entry: ChainEntry, fate: SettingsFate): ChainEntry {
  return fate === 'drop' ? { ...entry, settings: undefined } : entry
}

export function PresetEditor({
  id: initialId,
  preset: initial,
  takenIds,
  models,
  voices,
  busy,
  notice,
  onSave,
  onCancel,
}: {
  /** `null` for a new preset. */
  id: string | null
  preset: Preset
  takenIds: readonly string[]
  models: RouterSpeechModel[] | null
  /** `undefined` while loading, `null` when the router lists no voices. */
  voices: RouterVoice[] | null | undefined
  busy: boolean
  /** Why saving would be refused, when the record moved on. */
  notice: string | null
  onSave: (id: string, preset: Preset) => void
  onCancel: () => void
}) {
  const formId = useId()
  const nextKey = useRef(initial.chain.length)
  const [rows, setRows] = useState<Row[]>(() => initial.chain.map((entry, key) => ({ key, entry, original: entry })))
  const [rest, setRest] = useState<Omit<Preset, 'chain'>>(() => ({
    label: initial.label,
    fallback: initial.fallback,
    tags: initial.tags,
  }))
  const [newId, setNewId] = useState<string | null>(null)
  const fates = rows.map((row) => settingsFate(row.entry, row.original, models, row.choice))
  const draft: Preset = { ...rest, chain: rows.map((row, index) => settled(row.entry, fates[index])) }
  const id = initialId ?? newId ?? presetIdFrom(draft.label ?? '', takenIds)
  const unresolved = fates.indexOf('unresolved')
  const problem =
    presetProblem(id, draft) ??
    (initialId === null && takenIds.includes(id) ? 'That id is taken.' : null) ??
    (unresolved >= 0 ? `Say what happens to the provider settings of voice ${unresolved + 1}.` : null)
  const modelSuggestions = routerModelOptions(models, '').filter((option) => option.value !== '')

  const setEntry = (key: number, change: (entry: ChainEntry) => ChainEntry) =>
    setRows((all) => all.map((row) => (row.key === key ? { ...row, entry: change(row.entry) } : row)))
  const choose = (key: number, keep: boolean) =>
    setRows((all) => all.map((row) => (row.key === key ? { ...row, choice: { model: row.entry.model, keep } } : row)))

  return (
    <SectionCard
      title={initialId ? `Edit ${initial.label?.trim() || initialId}` : 'New preset'}
      description="The voices are tried in order through the router; the first that answers reads."
      actions={
        <>
          <ShadcnButton variant="ghost" onClick={onCancel} disabled={busy}>
            Cancel
          </ShadcnButton>
          <ShadcnButton
            disabled={busy || problem !== null || notice !== null}
            onClick={() => onSave(id, cleanPreset(draft))}
            aria-describedby={problem ? `${formId}-problem` : undefined}
          >
            Save preset
          </ShadcnButton>
        </>
      }
    >
      <Facts>
        <Fact label="Name" hint="What people see in pickers.">
          <ShadcnInput
            disabled={busy}
            className="voice-language-input"
            aria-label="Preset name"
            value={rest.label ?? ''}
            onChange={(event) => setRest((r) => ({ ...r, label: event.target.value }))}
            placeholder="English"
            autoComplete="off"
          />
        </Fact>
        <Fact
          label="Id"
          hint={
            initialId ? 'Callers name the preset by its id; it cannot change.' : 'Callers name the preset by its id.'
          }
        >
          {initialId ? (
            <span className="voice-mono voice-row-value">{initialId}</span>
          ) : (
            <ShadcnInput
              disabled={busy}
              className="voice-language-input"
              aria-label="Preset id"
              value={id}
              onChange={(event) => setNewId(event.target.value)}
              autoComplete="off"
              spellCheck={false}
            />
          )}
        </Fact>
        <Fact label="Voices" hint="Tried from the top." stack>
          <div className="voice-chain-editor">
            <datalist id={`${formId}-models`}>
              {modelSuggestions.map((option) => (
                <option key={option.value} value={option.value} label={option.label} />
              ))}
            </datalist>
            <ol className="voice-chain" aria-label="Voices, in order">
              {rows.map((row, index) => {
                const { key, entry } = row
                const label = `voice ${index + 1}`
                const known = Array.isArray(voices) && voices.some((v) => voiceMatches(v, entry.model))
                const pickable = known && entry.where !== 'device'
                const listed =
                  pickable && Array.isArray(voices) ? voiceOptions(voices, entry.model, entry.voice ?? '') : []
                return (
                  <li key={key} className="voice-chain-entry">
                    <ShadcnInput
                      disabled={busy}
                      aria-label={`Model for ${label}`}
                      list={`${formId}-models`}
                      value={entry.model}
                      onChange={(event) => {
                        const model = event.target.value
                        setEntry(key, (e) => ({ ...e, model }))
                      }}
                      placeholder="provider::model"
                      autoComplete="off"
                      spellCheck={false}
                    />
                    {pickable ? (
                      <OptionSelect
                        disabled={busy}
                        aria-label={`Voice for ${label}`}
                        value={entry.voice ?? ''}
                        options={listed}
                        onChange={(voice) => setEntry(key, (e) => ({ ...e, voice: voice || undefined }))}
                      />
                    ) : (
                      <ShadcnInput
                        disabled={busy}
                        aria-label={`Voice for ${label}`}
                        value={entry.voice ?? ''}
                        onChange={(event) => setEntry(key, (e) => ({ ...e, voice: event.target.value }))}
                        placeholder="Voice id (provider default when empty)"
                        autoComplete="off"
                        spellCheck={false}
                      />
                    )}
                    <OptionSelect
                      disabled={busy}
                      aria-label={`Where ${label} renders`}
                      value={entry.where ?? ''}
                      options={PLACES}
                      onChange={(where) =>
                        setEntry(key, (e) => ({
                          ...e,
                          where: where === 'device' || where === 'engine' ? where : undefined,
                        }))
                      }
                    />
                    <span className="voice-model-actions">
                      <IconButton
                        size="sm"
                        variant="ghost"
                        label={`Move ${label} up`}
                        disabled={busy || index === 0}
                        onClick={() => setRows((all) => moveItem(all, index, -1))}
                      >
                        <ArrowUp />
                      </IconButton>
                      <IconButton
                        size="sm"
                        variant="ghost"
                        label={`Move ${label} down`}
                        disabled={busy || index === rows.length - 1}
                        onClick={() => setRows((all) => moveItem(all, index, 1))}
                      >
                        <ArrowDown />
                      </IconButton>
                      <IconButton
                        size="sm"
                        variant="ghost"
                        className="voice-model-remove"
                        label={`Remove ${label}`}
                        disabled={busy}
                        onClick={() => setRows((all) => all.filter((row) => row.key !== key))}
                      >
                        <X />
                      </IconButton>
                    </span>
                    <ChainSettingsNote
                      disabled={busy}
                      fate={fates[index]}
                      names={Object.keys(entry.settings ?? {})}
                      onChoose={(keep) => choose(key, keep)}
                    />
                  </li>
                )
              })}
            </ol>
            <div className="voice-inline-actions">
              <ShadcnButton
                disabled={busy}
                variant="secondary"
                size="sm"
                onClick={() => {
                  const key = nextKey.current++
                  setRows((all) => [...all, { key, entry: { model: '' } }])
                }}
              >
                <Plus /> Add voice
              </ShadcnButton>
              {voices === null ? (
                <span className="voice-row-hint">This router lists no voices; type each voice id.</span>
              ) : null}
            </div>
          </div>
        </Fact>
        <Fact label="When a voice fails">
          <OptionSelect
            disabled={busy}
            aria-label="When a voice fails"
            value={rest.fallback ?? 'chain'}
            options={FALLBACKS}
            onChange={(fallback) => setRest((r) => ({ ...r, fallback: fallback === 'fail' ? 'fail' : 'chain' }))}
          />
        </Fact>
        <Fact
          label="Direction tag"
          hint="A tag the first voice reads as a direction, such as [calm]; a fallback voice gets none."
        >
          <span className="voice-inline-actions">
            <OptionSelect
              disabled={busy}
              aria-label="Where the tag goes"
              value={rest.tags?.placement ?? ''}
              options={PLACEMENTS}
              onChange={(placement) =>
                setRest((r) => ({
                  ...r,
                  tags:
                    placement === 'clause' || placement === 'sentence'
                      ? { tag: r.tags?.tag ?? '', placement }
                      : undefined,
                }))
              }
            />
            {rest.tags ? (
              <ShadcnInput
                disabled={busy}
                className="voice-tag-input"
                aria-label="Tag"
                value={rest.tags.tag}
                onChange={(event) =>
                  setRest((r) => ({ ...r, tags: r.tags ? { ...r.tags, tag: event.target.value } : undefined }))
                }
                placeholder="[calm]"
                autoComplete="off"
              />
            ) : null}
          </span>
        </Fact>
      </Facts>
      {notice ? (
        <p className="voice-panel-note" role="alert">
          {notice}
        </p>
      ) : null}
      {problem ? (
        <p id={`${formId}-problem`} className="voice-panel-note" role="status">
          {problem}
        </p>
      ) : null}
    </SectionCard>
  )
}
