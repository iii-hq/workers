import { useEffect, useRef } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import { resolveBindings } from '@/lib/keybindings/registry'
import { usePaneActions } from '@/lib/pane-actions'
import { requestPanelOpen } from '@/lib/panel-context'
import { useExtPages } from '@/lib/ui-slots'
import type { TabScreen } from '@/lib/workspace-tabs'
import type { PageCommandsApi, PageShortcut } from '@/types/injectable-ui'

interface ChatPageButtonsProps {
  conversationId: string
  /** The chat pane's commands: a page's shortcut works anywhere in the chat. */
  commands?: PageCommandsApi
  /** A finger's target, on a phone. */
  touch?: boolean
}

/**
 * The buttons worker pages have in every chat's header
 * (`PageRegistration.chatButton`), a terminal for one: each opens its page
 * beside this chat and closes it again. A phone shows one panel at a time, so
 * there the button goes to the page and the page has its own way back.
 */
export function ChatPageButtons({
  conversationId,
  commands,
  touch = false,
}: ChatPageButtonsProps) {
  const actions = usePaneActions()
  const pages = useExtPages().filter((page) => page.chatButton)
  return pages.map((page) => {
    const screen: TabScreen = `ext:${page.id}`
    return (
      <ChatPageButton
        key={page.id}
        page={page}
        // Without panes the button only goes to the page: no state to tell.
        open={actions?.openScreens.includes(screen)}
        commands={commands}
        touch={touch}
        onToggle={() =>
          actions
            ? actions.togglePage(screen)
            : requestPanelOpen({ pageId: page.id, conversationId })
        }
      />
    )
  })
}

/** `⌘J` on a Mac, `Ctrl+J` elsewhere. */
function shortcutText(shortcut: PageShortcut | undefined): string | null {
  const platform = shortcutPlatform()
  const binding =
    typeof shortcut === 'object'
      ? resolveBindings(shortcut, platform)[0]
      : shortcut
  return binding
    ? formatBinding(binding, platform).join(platform === 'mac' ? '' : '+')
    : null
}

function ChatPageButton({
  page,
  open,
  commands,
  touch,
  onToggle,
}: {
  page: ReturnType<typeof useExtPages>[number]
  open?: boolean
  commands?: PageCommandsApi
  touch: boolean
  onToggle: () => void
}) {
  const { id, title, chatButton } = page
  const shortcut = chatButton?.shortcut
  // The command reads the newest toggle: registering again on every render
  // would take the key away for a moment each time.
  const toggle = useRef(onToggle)
  useEffect(() => {
    toggle.current = onToggle
  })
  useEffect(
    () =>
      commands?.register([
        {
          id: `toggle-${id}`,
          title: `Toggle ${title}`,
          detail: `Open or close ${title} beside this chat`,
          shortcut,
          firesWhileTyping: true,
          run: () => toggle.current(),
        },
      ]),
    [commands, id, title, shortcut],
  )
  const keys = shortcutText(shortcut)
  return (
    <IconButton
      label={title}
      tooltip={keys ? `${title} (${keys})` : title}
      aria-pressed={open}
      data-chat-page-button={id}
      size={touch ? 'touch' : 'md'}
      onClick={onToggle}
    >
      {chatButton?.icon}
    </IconButton>
  )
}
