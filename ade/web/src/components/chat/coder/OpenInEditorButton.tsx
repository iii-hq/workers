import { SquareArrowOutUpRight } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { copyTextToClipboard } from '@/lib/clipboard'
import { isOpenablePath } from '@/lib/editor-links'
import { EditorMenuItems, useCanOpenInEditor } from '../OpenInEditor'

/**
 * "open in editor" affordance for coder file-change rows: one button that
 * always opens the menu of editors, plus "Copy path".
 * Renders nothing for a path no link can name (result resolution failed —
 * `coder` results are jail-resolved absolute on success).
 */
export function OpenInEditorButton({
  path,
  line,
}: {
  path: string
  line?: number
}) {
  const [copied, setCopied] = useState(false)
  const canOpen = useCanOpenInEditor(path)
  if (!isOpenablePath(path)) return null

  const copyPath = () => {
    void copyTextToClipboard(path).then((ok) => {
      if (!ok) return
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1200)
    })
  }

  return (
    <DropdownMenu>
      <Tooltip>
        <TooltipTrigger
          render={
            <DropdownMenuTrigger asChild>
              <Button
                variant="quiet"
                size="icon-xs"
                aria-label="open in editor"
              >
                <SquareArrowOutUpRight className="size-4" aria-hidden />
              </Button>
            </DropdownMenuTrigger>
          }
        />
        <TooltipContent side="bottom">Open in editor</TooltipContent>
      </Tooltip>
      <DropdownMenuContent align="start">
        <EditorMenuItems target={{ path, kind: 'file', line }} />
        {canOpen ? <DropdownMenuSeparator /> : null}
        <DropdownMenuItem
          // Keep the menu open so the "copied" flip is visible.
          closeOnClick={false}
          onSelect={() => copyPath()}
        >
          {copied ? 'Copied' : 'Copy path'}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
