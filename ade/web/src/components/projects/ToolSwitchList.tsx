import { type ReactNode, useId, useMemo, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Badge } from '@/components/ui/Badge'
import { SearchField } from '@/components/ui/SearchField'
import { hashForWorkerPage } from '@/hooks/use-hash-route'
import { type ToolListState, useToolCatalog } from '@/hooks/use-tool-catalog'
import {
  filterToolRows,
  placesLine,
  type ToolKind,
  type ToolRow,
  type ToolSwitches,
  toolRows,
  WHO_OBEYS,
} from '@/lib/tool-switches'

const HEADINGS: Record<ToolKind, string> = {
  skills: 'Skills',
  servers: 'MCP servers',
}

/** What stands in for a list, by its state. */
const NOTES: Record<ToolKind, Record<ToolListState, string>> = {
  skills: {
    reading: 'Reading the skills…',
    slow: 'Still reading the skills. This takes longer than usual.',
    ready: 'No skills yet.',
    missing: "The iii-directory worker isn't running.",
    failed: 'The skills could not be read.',
  },
  servers: {
    reading: 'Reading the MCP servers…',
    slow: 'Still reading the MCP servers. This takes longer than usual.',
    ready: 'No MCP servers yet. Add one on the MCP client page.',
    missing: "The mcp-client worker isn't running.",
    failed: 'The MCP servers could not be read.',
  },
}

/** Under a list from before, when it can't be read again. */
const STALE = 'The list above is from before.'

/** The table of skills and MCP servers, one row per name, with a search. */
export function ToolSwitchList({
  kinds,
  switched,
  kept,
  control,
  controlLabel,
  error,
}: {
  kinds: readonly ToolKind[]
  /** The switches this table edits: their names show even when not installed. */
  switched: ToolSwitches
  /** Names that keep their row while their list can't be read. */
  kept: Record<ToolKind, readonly string[]>
  control: (row: ToolRow) => ReactNode
  /** What the control says, above the column. */
  controlLabel: string
  error?: (row: ToolRow) => string | undefined
}) {
  const ids = useId()
  const catalog = useToolCatalog(true)
  const [query, setQuery] = useState('')
  const rows = useMemo(
    () => ({
      skills: toolRows('skills', catalog.skills.rows, switched, kept.skills),
      servers: toolRows(
        'servers',
        catalog.servers.rows,
        switched,
        kept.servers,
      ),
    }),
    [catalog.skills.rows, catalog.servers.rows, switched, kept],
  )
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <p className="text-xs leading-5 text-ink-faint">{WHO_OBEYS}</p>
      <SearchField
        value={query}
        onChange={setQuery}
        aria-label="Search skills and servers"
        placeholder="Search skills and servers"
      />
      <div className="flex min-w-0 flex-col gap-5">
        {kinds.map((kind) => {
          const { state, rows: listed } = catalog[kind]
          const unread = state === 'missing' || state === 'failed'
          const shown = filterToolRows(rows[kind], query)
          const note =
            state !== 'ready' || rows[kind].length === 0
              ? NOTES[kind][state]
              : shown.length === 0
                ? 'Nothing matches.'
                : null
          return (
            <section
              key={kind}
              data-tool-list={kind}
              data-state={state}
              aria-labelledby={`${ids}-${kind}`}
              className="flex min-w-0 flex-col gap-2"
            >
              <div className="flex items-baseline justify-between gap-3">
                <h3
                  id={`${ids}-${kind}`}
                  className="text-sm font-semibold text-ink"
                >
                  {HEADINGS[kind]}
                </h3>
                {shown.length > 0 ? (
                  <span aria-hidden className="text-xs text-ink-faint">
                    {controlLabel}
                  </span>
                ) : null}
              </div>
              {shown.length > 0 ? (
                <ul className="flex min-w-0 flex-col divide-y divide-border rounded-lg border border-border">
                  {shown.map((row) => (
                    <ToolRowItem
                      key={row.key}
                      row={row}
                      control={control(row)}
                      error={error?.(row)}
                    />
                  ))}
                </ul>
              ) : null}
              <div className="flex flex-wrap items-center gap-2 text-xs text-ink-faint">
                <p role="status">
                  {unread && listed && shown.length > 0
                    ? `${note} ${STALE}`
                    : note}
                </p>
                {unread ? (
                  <Button
                    type="button"
                    size="xs"
                    variant="outline"
                    onClick={() => catalog.retry(kind)}
                  >
                    Try again
                  </Button>
                ) : null}
              </div>
            </section>
          )
        })}
      </div>
    </div>
  )
}

function ToolRowItem({
  row,
  control,
  error,
}: {
  row: ToolRow
  control: ReactNode
  error?: string
}) {
  const place = placesLine(row)
  return (
    <li
      data-tool-row={row.key}
      className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 px-3 py-2.5"
    >
      <div className="flex min-w-0 flex-1 basis-48 flex-col gap-0.5">
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <span className="min-w-0 text-sm font-medium wrap-anywhere text-ink">
            {row.name}
          </span>
          {row.title ? (
            <span className="min-w-0 truncate text-xs text-ink-faint">
              {row.title}
            </span>
          ) : null}
          {row.installed === false ? <Badge>Not installed</Badge> : null}
        </div>
        {row.description ? (
          <p className="line-clamp-2 text-xs leading-5 wrap-anywhere text-ink-faint">
            {row.description}
          </p>
        ) : null}
        {place ? (
          <p className="text-xs leading-5 wrap-anywhere text-ink-faint">
            {place}
          </p>
        ) : null}
        {row.note ? (
          <p className="text-xs leading-5 text-ink-faint">{row.note}</p>
        ) : null}
        {row.turnedOff ? (
          <p className="text-xs leading-5 text-ink-faint">
            Turned off on the{' '}
            {/* In a tab of its own: what isn't saved here stays. */}
            <a
              href={hashForWorkerPage('mcp-client', 'mcp-client-servers', {
                server: row.name,
              })}
              target="_blank"
              rel="noopener noreferrer"
              className="underline underline-offset-2 hover:text-ink"
            >
              MCP client page
            </a>
            , for all of iii.
          </p>
        ) : null}
        {error ? (
          <p role="alert" className="text-xs text-alert">
            {error}
          </p>
        ) : null}
      </div>
      <div className="shrink-0">{control}</div>
    </li>
  )
}
