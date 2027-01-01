import { type MouseEvent, type ReactNode, useContext } from 'react'
import { MermaidStreamingContext } from '@/components/ui/MermaidDiagram'
import { chatFromLink, type LinkedChat, openLinkedChat } from '@/lib/chat-link'
import { useMentionView } from '@/lib/mentions/views'
import { WorkerMentionPill } from './WorkerMentionPill'

interface ChatAddressProps {
  href: string
  chat: LinkedChat
  className?: string
  children?: ReactNode
}

/**
 * An address of this console for a chat or one of its messages. On its own it
 * is the chat's `@session` pill; a link with words of its own keeps them. Both
 * open here instead of in a new tab. While a reply is being written, its end
 * may be half an address, so nothing is looked up yet.
 */
export function ChatAddress(props: ChatAddressProps) {
  const writing = useContext(MermaidStreamingContext)
  const bare =
    typeof props.children === 'string' && chatFromLink(props.children) !== null
  return bare && !writing ? (
    <BareChatAddress {...props} />
  ) : (
    <ChatAddressLink {...props} />
  )
}

/** The pill once the chat is known, so there is always something to click. */
function BareChatAddress(props: ChatAddressProps) {
  const { sessionId, entryId } = props.chat
  const state = useMentionView('session', sessionId)
  return state.status === 'ready' && state.view.open ? (
    <WorkerMentionPill
      name="session"
      id={sessionId}
      entryId={entryId}
      openOnClick
    />
  ) : (
    <ChatAddressLink {...props} />
  )
}

function ChatAddressLink({
  href,
  chat,
  className,
  children,
}: ChatAddressProps) {
  const open = (event: MouseEvent) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    if (openLinkedChat(chat)) event.preventDefault()
  }
  return (
    <a
      href={href}
      onClick={open}
      className={className}
      target="_blank"
      rel="noopener noreferrer"
    >
      {children}
    </a>
  )
}
