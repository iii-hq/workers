import {
  Check,
  Copy,
  FileCode,
  FileSpreadsheet,
  FileText,
  ImageIcon,
  MessageSquareText,
} from '@iii-workers/icons'
import {
  type ComponentProps,
  type RefObject,
  useContext,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { MermaidStreamingContext } from '@/components/ui/MermaidDiagram'
import { Table, TableViewport } from '@/components/ui/Table'
import {
  canCopyPictures,
  copyHtmlToClipboard,
  copyPictureToClipboard,
  copyTextToClipboard,
} from '@/lib/clipboard'
import {
  tableToChatText,
  tableToCsv,
  tableToHtml,
  tableToMarkdown,
} from '@/lib/table-copy'
import { cn } from '@/lib/utils'

/**
 * A table in rendered Markdown, with a button under its last column that
 * copies it. After T3 Code's `MarkdownTable.tsx` (see ade/NOTICE).
 *
 * The card's border and corners sit on the viewport, which stays the
 * column's width, so all four edges show while a wide table scrolls under
 * them. Inside, the table grows with its content (`inline-block
 * min-w-full`) rather than losing its last columns; cells wrap their text
 * at a bounded width, so one long column cannot crowd out the others.
 */
export function MarkdownTable({ className, ...rest }: ComponentProps<'table'>) {
  const table = useRef<HTMLTableElement>(null)
  const writing = useContext(MermaidStreamingContext)
  return (
    // The room below holds the button, while a reply is written too, so nothing
    // moves when it appears. Padding, not a margin: the last block of a text
    // loses its margin, and a box around it would cut the button off.
    <div
      data-markdown-table=""
      className="group/table relative mt-4 pb-7 not-last:-mb-3 pointer-coarse:pb-11"
    >
      <TableViewport
        variant="framed"
        // A keyboard stop: Safari focuses no scroll container on its own.
        tabIndex={0}
      >
        <div
          data-slot="table-frame"
          className="inline-block min-w-full align-top"
        >
          <Table
            density="compact"
            inset
            variant="data"
            className={className}
            {...rest}
            ref={table}
          />
        </div>
      </TableViewport>
      {writing ? null : <CopyTableButton table={table} />}
    </div>
  )
}

interface Format {
  label: string
  Icon: typeof Copy
  copy: (table: HTMLTableElement) => Promise<boolean>
  /** It makes a file, and the browser shows that; nothing was copied. */
  saves?: boolean
}

const draw = (table: HTMLTableElement) =>
  import('@/lib/table-png').then(({ renderTablePng }) => renderTablePng(table))

const PICTURE: Format = {
  label: 'Copy as picture',
  Icon: ImageIcon,
  copy: (table) => copyPictureToClipboard(() => draw(table)),
}

const PICTURE_FILE: Format = {
  label: 'Save as picture',
  Icon: ImageIcon,
  saves: true,
  copy: async (table) => {
    const url = URL.createObjectURL(await draw(table))
    const link = document.createElement('a')
    link.href = url
    link.download = 'table.png'
    link.click()
    window.setTimeout(() => URL.revokeObjectURL(url), 10_000)
    return true
  },
}

const FORMATS: Format[] = [
  {
    label: 'Copy as Markdown',
    Icon: FileText,
    copy: (table: HTMLTableElement) =>
      copyTextToClipboard(tableToMarkdown(table)),
  },
  {
    label: 'Copy as CSV',
    Icon: FileSpreadsheet,
    copy: (table: HTMLTableElement) => copyTextToClipboard(tableToCsv(table)),
  },
  {
    label: 'Copy as HTML',
    Icon: FileCode,
    // Mail and documents paste the table, a text field its markup.
    copy: (table: HTMLTableElement) => {
      const html = tableToHtml(table)
      return copyHtmlToClipboard(html, html)
    },
  },
  {
    label: 'Copy for chat apps',
    Icon: MessageSquareText,
    copy: (table: HTMLTableElement) => {
      const { html, text } = tableToChatText(table)
      return copyHtmlToClipboard(html, text)
    },
  },
]

function CopyTableButton({
  table,
}: {
  table: RefObject<HTMLTableElement | null>
}) {
  const [open, setOpen] = useState(false)
  const [copied, setCopied] = useState(false)
  const [failed, setFailed] = useState<Format | null>(null)
  const copiedTimer = useRef<number>(undefined)
  const attempts = useRef(0)
  const label = copied ? 'Copied' : 'Copy table'

  const run = async (format: Format) => {
    const { copy, saves } = format
    const own = ++attempts.current
    window.clearTimeout(copiedTimer.current)
    const attempt = async () =>
      table.current !== null && (await copy(table.current))
    // Waited for even when it fails at once: this click closes the menu first,
    // and would close it over the message.
    const ok = await attempt().catch((cause: unknown) => {
      console.error('a table could not be read', cause)
      return false
    })
    // A later choice takes over: a browser drops the write that still waited.
    if (own !== attempts.current) return
    setCopied(ok && !saves)
    if (ok) {
      copiedTimer.current = window.setTimeout(() => setCopied(false), 1200)
    } else {
      // The click closed the menu; what went wrong is said in it.
      setFailed(format)
      setOpen(true)
    }
  }

  return (
    // Under a finger it is the button's 44px reach that clears the cells.
    <div
      data-table-copy=""
      className={cn(
        'absolute right-0 bottom-0.5 transition-opacity select-none pointer-coarse:bottom-2.5',
        !open &&
          !copied &&
          'opacity-0 group-focus-within/table:opacity-100 group-hover/table:opacity-100 pointer-coarse:opacity-100',
      )}
    >
      <DropdownMenu
        open={open}
        onOpenChange={(next) => {
          setOpen(next)
          if (next) setFailed(null)
        }}
      >
        <Tooltip>
          <TooltipTrigger
            render={
              <DropdownMenuTrigger
                render={<Button type="button" variant="quiet" size="icon-xs" />}
                aria-label={label}
              >
                {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
              </DropdownMenuTrigger>
            }
          />
          <TooltipContent side="top">{label}</TooltipContent>
        </Tooltip>
        <ChatMenuContent align="end" className="min-w-52">
          {failed ? (
            <p role="alert" className="max-w-52 px-2 py-1.5 text-xs text-alert">
              {failed.saves
                ? 'Could not save the picture. Try again.'
                : 'Could not copy the table. Try again, or select it and copy the selection.'}
            </p>
          ) : null}
          {[...FORMATS, canCopyPictures() ? PICTURE : PICTURE_FILE].map(
            (format) => (
              <ChatMenuItem key={format.label} onClick={() => void run(format)}>
                <format.Icon aria-hidden />
                {format.label}
              </ChatMenuItem>
            ),
          )}
        </ChatMenuContent>
      </DropdownMenu>
    </div>
  )
}
