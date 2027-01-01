import { useChatNumbersShown } from '@/lib/keybindings/held-keys'

/** The digit that opens this chat, over the end of its row while the other keys
 *  of the shortcut are held. It subscribes by itself: the list isn't drawn. */
export function ChatNumber({ at }: { at: number | undefined }) {
  const shown = useChatNumbersShown()
  if (!shown || at === undefined) return null
  return (
    <kbd
      aria-hidden
      data-chat-number=""
      // As wide as the time it stands over.
      className="pointer-events-none absolute top-1/2 right-1.5 flex h-5 min-w-9 -translate-y-1/2 items-center justify-center rounded-sm bg-muted font-inter text-xs font-medium text-foreground shadow-keycap"
    >
      {at}
    </kbd>
  )
}
