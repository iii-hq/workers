/**
 * The router's speech models for one family, fetched on mount and on explicit refresh.
 * `null` while loading, `[]` when the router is absent or lists none; the
 * error names why so a page can say it.
 */
import { useEffect, useState } from 'react'
import { routerSpeechModels } from './client'
import { errorMessage } from '@iii-dev/console-ui/format'
import type { DoctorResponse, ExtensionIii, RouterSpeechModel } from './types'

export interface RouterModelsState {
  models: RouterSpeechModel[] | null
  error: string | null
}

export function useRouterSpeechModels(iii: ExtensionIii, modality: 'stt' | 'tts', enabled: boolean, refreshSignal = 0): RouterModelsState {
  const [state, setState] = useState<RouterModelsState>({ models: null, error: null })
  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    routerSpeechModels(iii, modality)
      .then((res) => {
        if (!cancelled) setState({ models: res.models ?? [], error: null })
      })
      .catch((err: unknown) => {
        if (!cancelled) setState({ models: [], error: errorMessage(err) })
      })
    return () => {
      cancelled = true
    }
  }, [iii, modality, enabled, refreshSignal])
  return state
}

/** What a new dictation sends when no language override changes the route. */
export function dictationNotice(stt: Pick<DoctorResponse['stt'], 'model' | 'dictation_model' | 'live_service'>): string {
  const model = stt.dictation_model ?? stt.model
  if (stt.live_service) return `New dictation sessions send audio to ${stt.live_service} while you speak.`
  return model === 'router picks'
    ? 'The router chooses a provider for each finished sentence in new sessions.'
    : `New dictation sessions send finished sentences to ${model}.`
}

/** The config value for a router model: the console's `provider::model` form. */
export function routerModelValue(model: RouterSpeechModel): string {
  return `${model.provider}::${model.id}`
}

export function routerModelOptions(
  models: RouterSpeechModel[] | null,
  current: string,
): Array<{ value: string; label: string; description?: string }> {
  const options: Array<{ value: string; label: string; description?: string }> = (models ?? []).map((m) => ({
    value: routerModelValue(m),
    label: m.display_name ?? m.id,
    description: `${m.provider}${m.speech?.languages?.length ? ` · ${m.speech.languages.length} languages` : ''}`,
  }))
  if (current && !options.some((o) => o.value === current)) options.push({ value: current, label: current })
  options.unshift({ value: '', label: 'Let the router pick', description: 'First provider that offers one' })
  return options
}
