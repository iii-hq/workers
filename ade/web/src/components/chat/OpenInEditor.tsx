import {
  ChevronDown,
  Settings,
  SquareArrowOutUpRight,
} from '@iii-workers/icons'
import { useEffect } from 'react'
import { DropdownMenuShortcut } from '@/components/shadcn/dropdown-menu'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { IconButton } from '@/components/ui/IconButton'
import { TOUCH_ONLY_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import {
  type EditorTarget,
  editorLabel,
  isOpenablePath,
} from '@/lib/editor-links'
import { requestEditorSettings } from '@/lib/editor-settings-request'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import { openInEditor } from '@/lib/open-in-editor'
import { useEditors, usePreferredEditor } from '@/lib/preferred-editor'
import type { PageCommandsApi } from '@/types/injectable-ui'

/** ⌘O adds a folder and ⇧⌘O starts a chat, so this takes the modifiers of
 * the go-to keys: ⌃⌘ on a Mac, Alt+Shift elsewhere. */
export const OPEN_IN_EDITOR_SHORTCUT = {
  mac: ['Ctrl+Cmd+O'],
  other: ['Alt+Shift+O'],
} as const

/** Whether `path` can open in an editor here: a phone or a tablet has none
 * that answers these links. */
export function useCanOpenInEditor(path: string | null): path is string {
  const touchOnly = useMediaQuery(TOUCH_ONLY_QUERY)
  return !touchOnly && path !== null && isOpenablePath(path)
}

function shortcutCaps(): string[] {
  const platform = shortcutPlatform()
  return formatBinding(OPEN_IN_EDITOR_SHORTCUT[platform][0], platform)
}

/** One row per editor and their settings, for any menu. */
export function EditorMenuItems({
  target,
  shortcut = false,
}: {
  target: EditorTarget
  /** The shortcut opens this same target, so the preferred row shows it. */
  shortcut?: boolean
}) {
  const preferred = usePreferredEditor()
  const editors = useEditors()
  if (!useCanOpenInEditor(target.path)) return null
  return (
    <>
      {editors.map(({ id, label }) => (
        <DropdownMenuItem key={id} onSelect={() => openInEditor(target, id)}>
          <SquareArrowOutUpRight
            aria-hidden
            className="size-4 text-ink-faint"
          />
          Open in {label}
          {shortcut && id === preferred ? (
            <DropdownMenuShortcut>
              {shortcutCaps().join(' ')}
            </DropdownMenuShortcut>
          ) : null}
        </DropdownMenuItem>
      ))}
      <DropdownMenuItem onSelect={() => requestEditorSettings()}>
        <Settings aria-hidden className="size-4 text-ink-faint" />
        Editor settings…
      </DropdownMenuItem>
    </>
  )
}

/** The chat header's button: the chat's folder in the preferred editor, and
 * a menu to pick another. */
export function OpenInEditorControl({ folder }: { folder: string | null }) {
  const label = `Open in ${editorLabel(usePreferredEditor())}`
  if (!useCanOpenInEditor(folder)) return null
  const target: EditorTarget = { path: folder, kind: 'folder' }
  return (
    // In a narrow pane the chat's title comes first.
    <div className="flex items-center @max-[24rem]:hidden">
      <IconButton
        label={label}
        tooltip={`${label} (${shortcutCaps().join(' ')})`}
        onClick={() => openInEditor(target)}
      >
        <SquareArrowOutUpRight aria-hidden />
      </IconButton>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <IconButton label="Choose an editor" size="xs">
            <ChevronDown aria-hidden />
          </IconButton>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <EditorMenuItems target={target} shortcut />
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}

/** The chat pane's shortcut and its row in the palette. */
export function useOpenInEditorCommand(
  commands: PageCommandsApi | undefined,
  folder: string | null,
): void {
  const title = `Open in ${editorLabel(usePreferredEditor())}`
  const editors = useEditors()
  const canOpen = useCanOpenInEditor(folder)
  useEffect(() => {
    if (!commands || !folder || !canOpen) return
    return commands.register([
      {
        // The palette keeps one row per id: two chats in two folders are two.
        id: `open-in-editor:${folder}`,
        title,
        detail: `Open ${folder.split(/[\\/]/).filter(Boolean).at(-1) ?? folder} (${folder})`,
        keywords: ['editor', 'ide', 'folder', ...editors.map((e) => e.label)],
        shortcut: OPEN_IN_EDITOR_SHORTCUT,
        firesWhileTyping: true,
        run: () => openInEditor({ path: folder, kind: 'folder' }),
      },
    ])
  }, [commands, folder, canOpen, title, editors])
}
