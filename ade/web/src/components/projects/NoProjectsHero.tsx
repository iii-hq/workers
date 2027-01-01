/**
 * A new chat's page, for somebody who has no project yet.
 *
 * Taken from T3 Code (apps/web/src/components/NoProjectsHero.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: the chat is there already, with its composer. What is written in it
 * goes along into the project.
 */
import { MessageSquareText, Plus } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { listSavedFolders } from '@/lib/backend/folders'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { requestPaletteOpen } from '@/lib/palette/open-request'

/** No project and no folder yet, and nobody has said "without one" either. */
export function useNoProjects(chatId: string | undefined): boolean {
  const ctx = useConversationsCtxOptional()
  const enabled = ctx?.shellAvailable === true && ctx.backend?.id === 'real'
  const { available, loaded, error, projects } = useChatProjects(enabled)
  const none = enabled && available && loaded && !error && projects.length === 0
  const [noFolders, setNoFolders] = useState(false)
  const chat = ctx?.conversations.find((c) => c.id === chatId)
  const folder = chat?.workingDir
  // biome-ignore lint/correctness/useExhaustiveDependencies: a folder picked for this chat is saved, so the list is read again.
  useEffect(() => {
    if (!none) return
    let gone = false
    void listSavedFolders().then(
      (folders) => {
        if (!gone) setNoFolders(folders.length === 0)
      },
      () => undefined,
    )
    return () => {
      gone = true
    }
  }, [none, folder])

  return none && noFolders && chat?.draft === true && !chat.noProject
}

/** `children` is the page for everybody else. */
export function OrNoProjects({
  chatId,
  children,
}: {
  chatId: string | undefined
  children: ReactNode
}) {
  return useNoProjects(chatId) ? <NoProjectsHero chatId={chatId} /> : children
}

export function NoProjectsHero({ chatId }: { chatId: string | undefined }) {
  const ctx = useConversationsCtxOptional()
  return (
    <div className="flex flex-col items-center gap-5 text-center">
      <div className="flex max-w-full flex-col items-center gap-3">
        <h1 className="text-balance font-inter text-2xl font-normal tracking-tight text-ink @2xl:text-3xl">
          What should we work on?
        </h1>
        <p className="max-w-md text-pretty font-inter text-sm leading-relaxed text-ink-faint">
          Add a project, or start without one.
        </p>
      </div>
      <div className="flex flex-wrap items-center justify-center gap-2">
        <Button
          onClick={() => requestPaletteOpen({ page: 'add-project', chatId })}
        >
          <Plus aria-hidden className="size-4" />
          Add project
        </Button>
        <Button
          variant="outline"
          onClick={() => chatId && ctx?.chooseNoProject(chatId)}
        >
          <MessageSquareText aria-hidden className="size-4" />
          Start without a project
        </Button>
      </div>
    </div>
  )
}
