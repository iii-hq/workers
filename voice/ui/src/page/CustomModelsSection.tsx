import { type Host, ShadcnButton, ShadcnInput } from '@iii-dev/console-ui'
import { Check, Plus, Trash2 } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { inspectCustomModel } from '../lib/client'
import { patchConfig, setPath } from '../lib/config'
import { savedCustomModelPaths, useWhisperModelConfig } from '../lib/models'
import type { CustomModelEntry } from '../lib/types'
import { StatusBadge } from '../ui/status'
import type { Notice } from './Overview'
import { formatBytes, PanelBody, SectionCard, useBusyAction, useVoiceFresh } from './shared'

const CUSTOM_PATHS = ['stt', 'whisper_cpp', 'custom_models']

export function CustomModelsSection({ host, models, activePath, onNotice, onChanged }: {
  host: Host
  models: readonly CustomModelEntry[]
  activePath?: string
  onNotice: (notice: Notice) => void
  onChanged: () => void
}) {
  const inputId = useId()
  const [path, setModelPath] = useState('')
  const fresh = useVoiceFresh()
  const [busy, run] = useBusyAction(onNotice, onChanged)

  const save = async (entered: string) => {
    const model = await inspectCustomModel(host.iii, entered)
    await patchConfig(host.iii, (current) => {
      const paths = savedCustomModelPaths(current)
      return paths.includes(model.path) ? current : setPath(current, CUSTOM_PATHS, [...paths, model.path])
    })
    setModelPath('')
  }

  return (
    <SectionCard title="Custom transcription models" description="Save a Whisper GGML model file from the worker machine.">
      <PanelBody>
        <form className="voice-row-text" onSubmit={(event) => {
          event.preventDefault()
          if (fresh && busy === null && path.trim()) run('save-path', save(path.trim()), 'Custom model saved.')
        }}>
          <label htmlFor={inputId} className="voice-row-label">Model file path</label>
          <div className="voice-inline-actions">
            <ShadcnInput id={inputId} className="voice-language-input" value={path}
              onChange={(event) => setModelPath(event.target.value)} placeholder="/models/ggml-custom.bin"
              disabled={busy !== null} autoComplete="off" />
            <ShadcnButton type="submit" disabled={!fresh || busy !== null || !path.trim()}><Plus /> Add custom model</ShadcnButton>
          </div>
        </form>
      </PanelBody>
      {models.length > 0 ? <ul className="voice-model-list" aria-label="Custom transcription models">
        {models.map((model) => <li className="voice-model-row" key={model.path}>
          <div className="voice-model-main">
            <span className="voice-choice">
              <span className="voice-row-label">{model.name}</span>
              {activePath === model.path ? <StatusBadge tone="ok">In use for transcripts</StatusBadge> : null}
            </span>
            <span className="voice-row-hint">{model.size_bytes === null ? 'File unavailable or invalid' : formatBytes(model.size_bytes)}</span>
            <span className="voice-mono voice-row-hint">{model.path}</span>
          </div>
          <div className="voice-model-actions">
            {activePath !== model.path ? <ShadcnButton size="sm" variant="secondary"
              disabled={!fresh || busy !== null || model.size_bytes === null}
              aria-label={`Use for transcription: ${model.name}`}
              onClick={() => run('select-path', patchConfig(host.iii, (current) => useWhisperModelConfig(current, model.path)),
                `Transcripts use ${model.name}.`)}>
              <Check /> Use for transcription
            </ShadcnButton> : null}
            <ShadcnButton size="sm" variant="ghost" disabled={!fresh || busy !== null}
              aria-label={`Remove saved path: ${model.name}`}
              onClick={() => run('remove-path', patchConfig(host.iii, (current) =>
                setPath(current, CUSTOM_PATHS, savedCustomModelPaths(current).filter((path) => path !== model.path))),
              'Saved path removed. The model file was kept.')}>
              <Trash2 /> Remove saved path
            </ShadcnButton>
          </div>
        </li>)}
      </ul> : null}
    </SectionCard>
  )
}
