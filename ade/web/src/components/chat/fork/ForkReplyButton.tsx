// The button and its words are T3 Code's (AssistantForkButton in
// TimelineAssistantRows.tsx). Copyright (c) 2026 T3 Tools Inc., MIT.
import { GitFork } from '@iii-workers/icons'
import { useContext } from 'react'
import { ChatMenuItem } from '@/components/ui/ChatMenu'
import { IconButton } from '@/components/ui/IconButton'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import type { AssistantMessage } from '@/types/chat'
import { ForkContext, isForkReply } from './fork-links'

// viewport: phone chrome — the button is in the menu on phones, as "Side chat"
// beside it is (Message.tsx).

/** The fork of `reply`, or `null` where or while there can't be one. */
function useForkHere(reply: AssistantMessage) {
  const links = useContext(ForkContext)
  const fork = links?.fork
  if (!fork) return null
  if (!isForkReply(reply, links.unfinished)) return null
  const entryId = entryIdOfMessage(reply.id)
  return {
    busy: links.forking.has(entryId),
    run: () => void fork(entryId),
  }
}

/** Beside Copy on wide screens; on phones it is in the menu. */
export function ForkReplyButton({ reply }: { reply: AssistantMessage }) {
  const here = useForkHere(reply)
  if (!here) return null
  return (
    <IconButton
      label="Fork from this response"
      tooltipSide="top"
      size="sm"
      data-message-action="fork"
      className="max-sm:hidden"
      // Not `disabled`, which would take the focus along.
      aria-disabled={here.busy}
      onClick={here.run}
    >
      <GitFork
        className="size-4 shrink-0 group-aria-disabled/button:opacity-40"
        aria-hidden
      />
    </IconButton>
  )
}

export function ForkReplyMenuItem({ reply }: { reply: AssistantMessage }) {
  const here = useForkHere(reply)
  if (!here) return null
  return (
    <ChatMenuItem
      className="sm:hidden"
      data-message-action="fork-menu"
      disabled={here.busy}
      onClick={here.run}
    >
      <GitFork aria-hidden />
      Fork from this response
    </ChatMenuItem>
  )
}
