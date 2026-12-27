import { useEffect, useMemo, useState } from 'react'
import { useConversationsCtx } from '@/lib/conversations-context'
import {
  type ModelLibraryRequest,
  onModelLibraryRequest,
} from '@/lib/model-library/open'
import { type LibraryView, ModelLibraryDialog } from './ModelLibraryDialog'

/**
 * The Providers dialog for whoever asks (⌘K, the model picker's +, Settings),
 * opened on the page the request names.
 */
export function ModelLibraryHost() {
  const { modelOptions, presentProviders } = useConversationsCtx()
  const [request, setRequest] = useState<ModelLibraryRequest | null>(null)
  useEffect(() => onModelLibraryRequest(setRequest), [])

  const initialView = useMemo<LibraryView | undefined>(() => {
    if (request?.view === 'provider') {
      return { kind: 'provider', id: request.providerId }
    }
    if (request?.view === 'add-provider') return { kind: 'add-provider' }
    return undefined
  }, [request])

  return (
    <ModelLibraryDialog
      open={request !== null}
      onOpenChange={(next) => {
        if (!next) setRequest(null)
      }}
      options={modelOptions}
      providers={presentProviders}
      initialView={initialView}
      registryWorkers={
        request?.view === 'library' ? request.registryWorkers : undefined
      }
      initialQuery={request?.view === 'library' ? request.query : undefined}
    />
  )
}
