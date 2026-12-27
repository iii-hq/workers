import { useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { listSavedFolders } from '@/lib/backend/folders'
import { requestChatDialog } from '@/lib/chat-requests'
import { useConversationsCtxOptional } from '@/lib/conversations-context'

/** On a new chat's page, for somebody who has no project and no folder yet. */
export function FirstProjectOffer({ chatId }: { chatId?: string }) {
  const ctx = useConversationsCtxOptional()
  const enabled = ctx?.shellAvailable === true && ctx.backend.id === 'real'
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

  if (!none || !noFolders || !chat?.draft || chat.noProject) return null
  return (
    <div className="flex flex-wrap items-center justify-center gap-2">
      <Button
        variant="secondary"
        onClick={() => requestChatDialog('add-project')}
      >
        Add project
      </Button>
      <Button variant="ghost" onClick={() => ctx?.chooseNoProject(chat.id)}>
        Start without one
      </Button>
    </div>
  )
}
