import { useEffect, useMemo, useState } from 'react'
import { useFavoriteModels } from '@/hooks/use-favorite-models'
import { useConversationsCtx } from '@/lib/conversations-context'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  type ModelLibraryRequest,
  onModelLibraryRequest,
} from '@/lib/model-library/open'
import { type LibraryView, ModelLibraryDialog } from './ModelLibraryDialog'

/**
 * The Models dialog for whoever asks without a model picker of their own
 * (⌘K's provider rows): the same catalog, providers and favorites the composer's
 * picker edits, opened on the page the request names.
 */
export function ModelLibraryHost() {
  const { modelOptions, presentProviders } = useConversationsCtx()
  const [request, setRequest] = useState<ModelLibraryRequest | null>(null)
  useEffect(() => onModelLibraryRequest(setRequest), [])

  const favorites = useFavoriteModels(DEFAULT_HARNESS_ID, modelOptions)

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
      value={null}
      options={modelOptions}
      providers={presentProviders}
      pinned={favorites.pinned}
      thinkingLevel="default"
      onPinnedChange={favorites.arrange}
      onToggleFavorite={favorites.toggle}
      startsNewChats
      initialView={initialView}
      initialQuery={request?.view === 'library' ? request.query : undefined}
    />
  )
}
