import { useEffect, useRef, useState } from 'react'
import { chatLink } from '@/lib/chat-link'
import { copyTextToClipboard } from '@/lib/clipboard'
import type { PageCommandsApi } from '@/types/injectable-ui'

/**
 * T3 Code has Mod+Shift+C. In a browser that opens the inspector, so this is
 * on the tier of the go-to keys, where C already is "Go to chat".
 */
export const COPY_LINK_KEY = { mac: ['Ctrl+Cmd+K'], other: ['Alt+Shift+K'] }

const SAID_MS = 2_000

/** Copies the link to the open chat, from the palette and by key, and says so
 *  for a moment: a key leaves nothing else to see. */
export function CopyLinkCommand({
  commands,
  sessionId,
}: {
  commands: PageCommandsApi | undefined
  /** `null`: this chat has no link yet, or none of its own. */
  sessionId: string | null
}) {
  const [said, setSaid] = useState<string | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  useEffect(() => {
    if (!commands || sessionId === null) return
    return commands.register([
      {
        id: 'copy-link',
        title: 'Copy link to this chat',
        detail: 'Its address on this ADE',
        keywords: ['address', 'url', 'share'],
        shortcut: COPY_LINK_KEY,
        firesWhileTyping: true,
        run: async () => {
          const copied = await copyTextToClipboard(chatLink(sessionId))
          setSaid(copied ? 'Link copied' : 'The link could not be copied')
          clearTimeout(timer.current)
          timer.current = setTimeout(() => setSaid(null), SAID_MS)
        },
      },
    ])
  }, [commands, sessionId])
  return (
    <p
      role="status"
      className="truncate px-1 font-inter text-xs text-ink-faint not-empty:mb-1"
    >
      {said}
    </p>
  )
}
