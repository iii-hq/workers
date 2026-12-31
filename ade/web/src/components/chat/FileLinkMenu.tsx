import { errorMessage } from '@iii-dev/console-ui/format'
import { Copy, Download, FileDiff, FolderOpen, X } from '@iii-workers/icons'
import {
  type ComponentProps,
  type MouseEvent,
  type ReactNode,
  type RefObject,
  useRef,
  useState,
} from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/ui/DropdownMenu'
import { copyTextToClipboard } from '@/lib/clipboard'
import type { FileMentionRef } from '@/lib/file-mention-token'
import { useFileLinkActions, useOpenMessageFile } from '@/lib/file-navigation'
import { pictureType } from '@/lib/picture-type'
import { PictureOverChat } from './PictureOverChat'

/** Archives, disk images and installers: the IDE has nothing to show of them. */
const NOTHING_TO_SHOW =
  /\.(?:zip|7z|rar|tar|tgz|tbz2?|txz|gz|bz2|xz|zst|dmg|iso|img|pkg|deb|rpm|msi|exe|apk|aab|ipa|jar|vsix)$/i

/** How long the menu waits to know whether there is a diff. A row that came
    later would move the others away from under the pointer. */
const DIFF_WAIT_MS = 200

type Anchor = ComponentProps<typeof DropdownMenuContent>['anchor']

interface FileLinkMenu {
  /** For the link's own button. */
  trigger: {
    onContextMenu: (event: MouseEvent<HTMLElement>) => void
    'aria-haspopup'?: 'menu'
  }
  /** A plain click opens the menu, not the file. */
  insteadOfOpening: boolean
  openAtButton: () => void
  /** Set for a picture, which a click opens over the chat. */
  openPicture?: () => void
  /** The menu, the picture, and what is to say about a download. */
  content: ReactNode
}

function positionOf({ range, column }: FileMentionRef): string {
  if (!range) return ''
  return `:${range.from}${column ? `:${column}` : ''}`
}

/**
 * The menu of a file link in a chat: T3 Code's, with what a browser can do.
 * Null where links open nothing, or for a reference that names no file.
 */
export function useFileLinkMenu(
  button: RefObject<HTMLButtonElement | null>,
  reference: FileMentionRef | null | undefined,
): FileLinkMenu | null {
  const actions = useFileLinkActions()
  const openFile = useOpenMessageFile()
  // Not drawn before it is asked for: a reply can have a hundred links.
  const [menu, setMenu] = useState<{
    open: boolean
    anchor: Anchor
    openDiff: (() => void) | null
  }>()
  const [saving, setSaving] = useState<{ percent?: number }>()
  const [error, setError] = useState<string>()
  const [picture, setPicture] = useState(false)
  const download = useRef<AbortController>(null)
  if (!actions || !reference) return null

  const isPicture = pictureType(reference.path) !== null
  const insteadOfOpening = NOTHING_TO_SHOW.test(reference.path)
  const openMenu = async (anchor: Anchor) => {
    const openDiff = await Promise.race([
      actions.findDiff(reference).catch(() => null),
      new Promise<null>((resolve) =>
        window.setTimeout(resolve, DIFF_WAIT_MS, null),
      ),
    ])
    setMenu({ open: true, anchor, openDiff })
  }
  const attempt = async (action: () => void | Promise<void>) => {
    setError(undefined)
    try {
      await action()
    } catch (cause) {
      setError(errorMessage(cause))
    }
  }
  const save = async () => {
    const mine = new AbortController()
    download.current = mine
    setSaving({})
    try {
      await actions.download(reference, {
        signal: mine.signal,
        onProgress: (received, total) => {
          if (download.current === mine)
            setSaving({ percent: Math.floor((received / total) * 100) })
        },
      })
    } catch (cause) {
      if (!mine.signal.aborted) throw cause
    } finally {
      if (download.current === mine) {
        download.current = null
        setSaving(undefined)
      }
    }
  }
  const cancel = () => {
    download.current?.abort()
    download.current = null
    setSaving(undefined)
  }
  const copy = async (which: 'path' | 'relative') => {
    const text = actions.locate(reference)[which]
    if (!text || !(await copyTextToClipboard(text + positionOf(reference))))
      throw new Error('Could not copy the path.')
  }

  const showInIde = openFile
    ? () => void attempt(() => openFile(reference))
    : undefined

  return {
    insteadOfOpening,
    openPicture: isPicture ? () => setPicture(true) : undefined,
    openAtButton: () => void openMenu(button),
    trigger: {
      ...(insteadOfOpening ? { 'aria-haspopup': 'menu' } : {}),
      onContextMenu: (event) => {
        event.preventDefault()
        event.stopPropagation()
        const { clientX, clientY } = event
        // From the keyboard there is no pointer to open it at.
        const anchor =
          clientX === 0 && clientY === 0
            ? button
            : { getBoundingClientRect: () => new DOMRect(clientX, clientY) }
        void openMenu(anchor)
      },
    },
    content: (
      <>
        {menu ? (
          <DropdownMenu
            open={menu.open}
            onOpenChange={(open) => setMenu({ ...menu, open })}
          >
            <DropdownMenuContent
              anchor={menu.anchor}
              // What was picked may have opened a window or a question, which
              // has the keyboard now.
              finalFocus={() =>
                document.activeElement?.closest(
                  '[role="dialog"], [role="alertdialog"]',
                )
                  ? false
                  : button.current
              }
              aria-label={`${reference.path.split('/').pop()}: file options`}
            >
              {(insteadOfOpening || isPicture) && showInIde ? (
                <DropdownMenuItem onSelect={showInIde}>
                  <FolderOpen aria-hidden />
                  Show in IDE
                </DropdownMenuItem>
              ) : null}
              {menu.openDiff ? (
                <DropdownMenuItem onSelect={menu.openDiff}>
                  <FileDiff aria-hidden />
                  Open diff
                </DropdownMenuItem>
              ) : null}
              {saving ? (
                <DropdownMenuItem onSelect={cancel}>
                  <X aria-hidden />
                  Cancel download
                </DropdownMenuItem>
              ) : (
                <DropdownMenuItem onSelect={() => void attempt(save)}>
                  <Download aria-hidden />
                  Download
                </DropdownMenuItem>
              )}
              {isInFolder(actions, reference) ? (
                <DropdownMenuItem
                  onSelect={() => void attempt(() => copy('relative'))}
                >
                  <Copy aria-hidden />
                  Copy relative path
                </DropdownMenuItem>
              ) : null}
              <DropdownMenuItem
                onSelect={() => void attempt(() => copy('path'))}
              >
                <Copy aria-hidden />
                Copy full path
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
        {picture ? (
          <PictureOverChat
            reference={reference}
            onClose={() => setPicture(false)}
            onShowInIde={showInIde}
          />
        ) : null}
        {/* A file that came in one piece has nothing to say. */}
        {saving?.percent !== undefined ? (
          <span role="status" className="ml-2 text-xs text-ink-faint">
            Downloading, <span className="tabular-nums">{saving.percent}%</span>
          </span>
        ) : null}
        {error ? (
          <span role="alert" className="ml-2 break-words text-xs text-alert">
            {error}
          </span>
        ) : null}
      </>
    ),
  }
}

/** False too when the folder isn't known: a download or a copy then says so. */
function isInFolder(
  actions: NonNullable<ReturnType<typeof useFileLinkActions>>,
  reference: FileMentionRef,
): boolean {
  try {
    return actions.locate(reference).relative !== null
  } catch {
    return false
  }
}
