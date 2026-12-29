/**
 * `useModelProgress(host)` keeps the latest `voice::on-model-progress` event
 * per model id, received through `host.iii.on` + `host.iii.observe`, so any
 * section can show a download as it happens without polling.
 */

import type { Host } from '@iii-dev/console-ui'
import { useEffect, useId, useRef, useState } from 'react'
import type { ModelInfo, ModelProgressEvent } from './types'

const PROGRESS_FN = 'iii::voice-ui::model-progress'

export type ProgressById = Readonly<Record<string, ModelProgressEvent>>

export function useModelProgress(
  host: Host,
  onDone?: (event: ModelProgressEvent) => void,
  models?: readonly ModelInfo[],
): ProgressById {
  const [progress, setProgress] = useState<ProgressById>({})
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')

  const installed = useRef(new Set<string>())
  const finished = useRef(new Map<string, Set<string>>())
  useEffect(() => {
    const ids = new Set(models?.filter((model) => model.installed).map((model) => model.id))
    installed.current = ids
    for (const id of ids) finished.current.delete(id)
    setProgress((prev) => Object.fromEntries(Object.entries(prev).filter(([id]) => !ids.has(id))))
  }, [models])

  useEffect(() => {
    // A download may have finished while the observer was away.
    setProgress({})
    const localFn = `${PROGRESS_FN}::${instance}`
    finished.current.clear()
    const offHandler = host.iii.on<ModelProgressEvent>(localFn, (event) => {
      if (installed.current.has(event.id)) {
        if (event.done) onDone?.(event)
        return
      }
      if (!event.done && finished.current.get(event.id)?.has(event.file)) return
      if (event.done && !event.error) {
        const files = finished.current.get(event.id) ?? new Set<string>()
        files.add(event.file)
        finished.current.set(event.id, files)
      }
      setProgress((prev) => ({ ...prev, [event.id]: event }))
      if (event.done) onDone?.(event)
    })
    let offObserver: (() => void) | null = null
    try {
      offObserver = host.iii.observe('voice::on-model-progress', `${localFn}::${host.iii.browserId}`)
    } catch {
      offObserver = null
    }
    return () => {
      offObserver?.()
      offHandler()
    }
  }, [host, instance, onDone])

  return progress
}

export function percent(event: ModelProgressEvent | undefined): number | null {
  if (!event || event.done || event.total_bytes <= 0) return null
  return Math.max(0, Math.min(100, Math.round((event.received_bytes / event.total_bytes) * 100)))
}
