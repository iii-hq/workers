import { useEffect, useMemo, useState } from 'react'
import { AddHost } from '@/components/agent-registry/AddHost'
import { useConversationsCtx } from '@/lib/conversations-context'
import {
  type ModelLibraryRequest,
  onModelLibraryRequest,
} from '@/lib/model-library/open'
import { type LibraryView, ModelLibraryDialog } from './ModelLibraryDialog'

/**
 * The Providers dialog for whoever asks (⌘K, Settings), opened on the page the
 * request names, and the one for everything one can add (the model picker's +).
 */
export function ModelLibraryHost() {
  const { modelOptions, presentProviders } = useConversationsCtx()
  const [request, setRequest] = useState<ModelLibraryRequest | null>(null)
  useEffect(() => onModelLibraryRequest(setRequest), [])

  const initialView = useMemo<LibraryView | undefined>(() => {
    if (request?.view === 'provider') {
      return { kind: 'provider', id: request.providerId }
    }
    return undefined
  }, [request])

  const adds = request?.view === 'add-provider'
  return (
    <>
      <ModelLibraryDialog
        open={request !== null && !adds}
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
      <AddHost open={adds} onClose={() => setRequest(null)} />
    </>
  )
}
