/**
 * Entry rendering shared by `coder::tree` and `coder::list-folder` — both
 * surface the same `EntryKind` + `non_accessible` wire vocabulary, so the
 * icon pick and the "locked" marker live here once.
 */
import {
  File,
  FileText,
  FolderOpen,
  Link as LinkIcon,
  TriangleAlert,
} from '@iii-workers/icons'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { eyebrowClassName } from '@/components/ui/Eyebrow'
import { cn } from '@/lib/utils'
import type { EntryKind } from './parsers'

/** "Visible but locked" marker for non_accessible entries (C211 on use). */
export function LockedBadge() {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            className={cn(
              eyebrowClassName,
              'inline-flex cursor-help items-center gap-1 text-warn',
            )}
          >
            <TriangleAlert aria-hidden className="size-4" />
            locked
          </span>
        }
      />
      <TooltipContent side="bottom">
        matches non_accessible_globs — listed, but coder::* ops on it return
        C211
      </TooltipContent>
    </Tooltip>
  )
}

/** Mirror FsLsView's icon picks: symlink → link, dir → folder, known
 text/code extensions → FileText, everything else (incl. "other") → File. */
export function iconForEntry(kind: EntryKind, name: string) {
  if (kind === 'symlink') return LinkIcon
  if (kind === 'dir') return FolderOpen
  const lower = name.toLowerCase()
  if (/\.(md|txt|json|yml|yaml|toml|csv|log)$/.test(lower)) return FileText
  if (/\.(js|jsx|ts|tsx|py|rs|go|rb|sh|bash)$/.test(lower)) return FileText
  return File
}
