/**
 * `coder::list-folder` — paginated flat listing of one folder, the
 * follow-up call for `coder::tree` per_folder_limit stubs. Wire notes
 * (list_folder.rs): entries carry basenames only (full path = response
 * `path` + "/" + name), `page_size` echoes the EFFECTIVE size after
 * default fill / cap clamp (may differ from the request — show what was
 * actually used), and `non_accessible` is a plain bool, always
 * serialized, unlike tree's omit-when-false.
 */

import { formatBytes, formatMtime } from '@/components/chat/sandbox/format'
import { Chip, FooterPill } from '@/components/chat/sandbox/terminal/Terminal'
import {
  Table,
  TableBody,
  TableCell,
  TableFrame,
  TableRow,
  TableViewport,
} from '@/components/ui/Table'
import { LiveText } from '@/hooks/use-live-text'
import { iconForEntry, LockedBadge } from './entryShared'
import {
  type EntryKind,
  joinEntryPath,
  listFolderRequestSchema,
  listFolderResponseSchema,
  safeParseRequest,
  safeParseResponse,
} from './parsers'

interface ListFolderViewProps {
  input: unknown
  output?: unknown
  running?: boolean
}

export function ListFolderView({
  input,
  output,
  running,
}: ListFolderViewProps) {
  const req = safeParseRequest(listFolderRequestSchema, input)
  if (!req) return null
  const resp =
    output != null ? safeParseResponse(listFolderResponseSchema, output) : null

  return (
    <div className="border-t border-border">
      <div className=" border-b border-border px-3 py-2 flex flex-wrap items-center gap-1.5">
        <Chip label="path">{resp?.path ?? req.path ?? '.'}</Chip>
        {resp ? (
          <>
            <Chip label="page">
              {pageLabel(resp.page, resp.page_size, resp.total)}
            </Chip>
            {/* Effective size — the worker may clamp or default-fill it. */}
            <Chip label="size">{resp.page_size}</Chip>
            <Chip label="total">{resp.total}</Chip>
          </>
        ) : (
          <>
            {req.page != null ? <Chip label="page">{req.page}</Chip> : null}
            {req.page_size != null ? (
              <Chip label="size">{req.page_size}</Chip>
            ) : null}
          </>
        )}
        {running ? (
          <span className="font-mono text-meta text-ink-ghost animate-pulse">
            · listing…
          </span>
        ) : null}
      </div>

      {resp ? (
        resp.entries.length === 0 ? (
          <div className="px-3 py-3 font-mono text-body text-ink-ghost">
            {resp.total === 0
              ? '· directory is empty'
              : '· no entries on this page'}
          </div>
        ) : (
          <EntriesTable path={resp.path} entries={resp.entries} />
        )
      ) : (
        <div className="px-3 py-3 font-mono text-body text-ink-ghost">
          {running ? '· listing…' : '· no listing data'}
        </div>
      )}

      {resp?.has_more ? (
        <div className=" border-t border-border px-3 py-1.5">
          <FooterPill tone="warn">More pages available</FooterPill>
        </div>
      ) : null}
    </div>
  )
}

interface EntriesTableProps {
  /** Canonical folder path — the prefix for every entry basename. */
  path: string
  entries: {
    name: string
    kind: EntryKind
    size: number
    mtime: number
    non_accessible: boolean
  }[]
}

function EntriesTable({ path, entries }: EntriesTableProps) {
  return (
    <TableViewport>
      <TableFrame className="px-3">
        <Table density="compact" aria-label="Directory entries">
          <TableBody>
            {entries.map((e) => {
              const Icon = iconForEntry(e.kind, e.name)
              return (
                <TableRow key={e.name}>
                  <TableCell className="w-6 pr-1.5">
                    <Icon aria-hidden className="size-4 text-ink-faint" />
                  </TableCell>
                  <TableCell
                    className="font-code text-ink"
                    title={joinEntryPath(path, e.name)}
                  >
                    <span className="inline-flex items-center gap-1.5">
                      <span>{e.kind === 'dir' ? `${e.name}/` : e.name}</span>
                      {e.non_accessible ? <LockedBadge /> : null}
                    </span>
                  </TableCell>
                  <TableCell className="text-right text-ink-faint tabular-nums">
                    {e.kind === 'dir' ? '—' : formatBytes(e.size)}
                  </TableCell>
                  <TableCell className="whitespace-nowrap text-ink-faint tabular-nums">
                    <LiveText read={() => formatMtime(e.mtime)} />
                  </TableCell>
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
      </TableFrame>
    </TableViewport>
  )
}

/**
 * "page/totalPages" chip text. Both `total` and the EFFECTIVE
 * `page_size` come from the response, so the page count reflects what
 * the worker actually used (the requested size may have been clamped).
 */
export function pageLabel(
  page: number,
  pageSize: number,
  total: number,
): string {
  if (pageSize <= 0) return String(page)
  const totalPages = Math.max(1, Math.ceil(total / pageSize))
  return `${page}/${totalPages}`
}
