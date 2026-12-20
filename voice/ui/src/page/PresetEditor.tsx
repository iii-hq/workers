/**
 * One preset's editor: its name, the voices it tries in order (each a
 * router model and one of its voices, or a device-only entry), what a
 * failure means, and an optional direction tag. Models come from the
 * router's text-to-speech list and voices from `router::voices::list`;
 * without a voice list the voice is typed. Provider settings an entry
 * already carries are kept as they are.
 */

import { ShadcnButton, ShadcnInput } from '@iii-dev/console-ui'
import { ArrowDown, ArrowUp, Plus, X } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { routerModelOptions } from '../lib/router'
import {
  type ChainEntry,
  cleanPreset,
  moveEntry,
  type Preset,
  presetIdFrom,
  presetProblem,
  type RouterVoice,
  voiceOptions,
} from '../lib/speech-settings'
import type { RouterSpeechModel } from '../lib/types'
import { OptionSelect } from '../ui/option-select'
import { Fact, Facts, SectionCard } from './shared'

const PLACES = [
  { value: '', label: 'Engine or device', description: 'Rendered wherever the model runs' },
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

export function PresetEditor({
  id: initialId,
  preset: initial,
  takenIds,
  models,
  voices,
  busy,
  onSave,
  onCancel,
}: {
  /** `null` for a new preset. */
  id: string | null
  preset: Preset
  takenIds: readonly string[]
  models: RouterSpeechModel[] | null
  voices: RouterVoice[] | null
  busy: boolean
  onSave: (id: string, preset: Preset) => void
  onCancel: () => void
}) {
  const formId = useId()
  const [draft, setDraft] = useState<Preset>(initial)
  const [newId, setNewId] = useState<string | null>(null)
  const id = initialId ?? newId ?? presetIdFrom(draft.label ?? '', takenIds)
  const problem = presetProblem(id, draft) ?? (initialId === null && takenIds.includes(id) ? 'That id is taken.' : null)

  const setEntry = (index: number, change: Partial<ChainEntry>) =>
    setDraft((d) => ({ ...d, chain: d.chain.map((e, i) => (i === index ? { ...e, ...change } : e)) }))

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
            disabled={busy || problem !== null}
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
            className="voice-language-input"
            aria-label="Preset name"
            value={draft.label ?? ''}
            onChange={(event) => setDraft((d) => ({ ...d, label: event.target.value }))}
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
            <ol className="voice-chain" aria-label="Voices, in order">
              {draft.chain.map((entry, index) => {
                const settingsCount = Object.keys(entry.settings ?? {}).length
                const label = `voice ${index + 1}`
                return (
                  <li key={index} className="voice-chain-entry">
                    <OptionSelect
                      aria-label={`Model for ${label}`}
                      value={entry.model}
                      options={routerModelOptions(models, entry.model).filter((o) => o.value !== '')}
                      onChange={(model) => setEntry(index, { model, voice: undefined })}
                    />
                    {voices === null ? (
                      <ShadcnInput
                        aria-label={`Voice for ${label}`}
                        value={entry.voice ?? ''}
                        onChange={(event) => setEntry(index, { voice: event.target.value })}
                        placeholder="Voice id (provider default when empty)"
                        autoComplete="off"
                        spellCheck={false}
                      />
                    ) : (
                      <OptionSelect
                        aria-label={`Voice for ${label}`}
                        value={entry.voice ?? ''}
                        options={voiceOptions(voices, entry.model, entry.voice ?? '')}
                        onChange={(voice) => setEntry(index, { voice: voice || undefined })}
                      />
                    )}
                    <OptionSelect
                      aria-label={`Where ${label} renders`}
                      value={entry.where ?? ''}
                      options={PLACES}
                      onChange={(where) => setEntry(index, { where: where === 'device' ? 'device' : undefined })}
                    />
                    <span className="voice-model-actions">
                      <ShadcnButton
                        size="icon-sm"
                        variant="ghost"
                        aria-label={`Move ${label} up`}
                        disabled={index === 0}
                        onClick={() => setDraft((d) => ({ ...d, chain: moveEntry(d.chain, index, -1) }))}
                      >
                        <ArrowUp />
                      </ShadcnButton>
                      <ShadcnButton
                        size="icon-sm"
                        variant="ghost"
                        aria-label={`Move ${label} down`}
                        disabled={index === draft.chain.length - 1}
                        onClick={() => setDraft((d) => ({ ...d, chain: moveEntry(d.chain, index, 1) }))}
                      >
                        <ArrowDown />
                      </ShadcnButton>
                      <ShadcnButton
                        size="icon-sm"
                        variant="ghost"
                        className="voice-model-remove"
                        aria-label={`Remove ${label}`}
                        onClick={() => setDraft((d) => ({ ...d, chain: d.chain.filter((_, i) => i !== index) }))}
                      >
                        <X />
                      </ShadcnButton>
                    </span>
                    {settingsCount > 0 ? (
                      <span className="voice-row-hint voice-chain-note">
                        Keeps {settingsCount} provider setting{settingsCount === 1 ? '' : 's'}:{' '}
                        <span className="voice-mono">{Object.keys(entry.settings ?? {}).join(', ')}</span>
                      </span>
                    ) : null}
                  </li>
                )
              })}
            </ol>
            <div className="voice-inline-actions">
              <ShadcnButton
                variant="secondary"
                size="sm"
                onClick={() => setDraft((d) => ({ ...d, chain: [...d.chain, { model: '' }] }))}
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
            aria-label="When a voice fails"
            value={draft.fallback ?? 'chain'}
            options={FALLBACKS}
            onChange={(fallback) => setDraft((d) => ({ ...d, fallback: fallback === 'fail' ? 'fail' : 'chain' }))}
          />
        </Fact>
        <Fact label="Direction tag" hint="A tag the provider reads as a direction, such as [calm].">
          <span className="voice-inline-actions">
            <OptionSelect
              aria-label="Where the tag goes"
              value={draft.tags?.placement ?? ''}
              options={PLACEMENTS}
              onChange={(placement) =>
                setDraft((d) => ({
                  ...d,
                  tags:
                    placement === 'clause' || placement === 'sentence'
                      ? { tag: d.tags?.tag ?? '', placement }
                      : undefined,
                }))
              }
            />
            {draft.tags ? (
              <ShadcnInput
                className="voice-tag-input"
                aria-label="Tag"
                value={draft.tags.tag}
                onChange={(event) =>
                  setDraft((d) => ({ ...d, tags: d.tags ? { ...d.tags, tag: event.target.value } : undefined }))
                }
                placeholder="[calm]"
                autoComplete="off"
              />
            ) : null}
          </span>
        </Fact>
      </Facts>
      {problem ? (
        <p id={`${formId}-problem`} className="voice-panel-note" role="status">
          {problem}
        </p>
      ) : null}
    </SectionCard>
  )
}
