import {
  Badge,
  Button,
  Checkbox,
  Chip,
  EmptyState,
  type Host,
  Input,
  uiClasses,
} from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import {
  ChevronLeft,
  ChevronRight,
  MessageSquare,
  Pencil,
  Pin,
  PinOff,
  Search,
  Trash2,
  X,
} from '@iii-workers/icons'
import { useMemo, useState } from 'react'
import { type MemoryItem, pinTitle, recall } from './memory-data'
import { useDirtyDelta } from './widgets'

/**
 * The selected bank's memories, built for large banks: server-side pages of
 * `pageSize` (newest first) with explicit paging controls, and a search
 * box that runs `memory::recall` (the ranked scorer, not a client filter)
 * so finding one memory among 10k costs one call. Every row is editable in
 * place: pin, edit text (revision bump), tombstone delete. In-place edits
 * and the new-memory draft report into the page-level dirty guard; rows
 * are keyed by memory id, so an open edit survives live refreshes.
 */

/** Per-day capture counts for the last `days`, oldest first. */
export function activityBuckets(
  createdAts: number[],
  days: number,
  now = Date.now(),
): number[] {
  const buckets = new Array(days).fill(0)
  const dayMs = 86_400_000
  for (const at of createdAts) {
    const age = Math.floor((now - at) / dayMs)
    if (age >= 0 && age < days) buckets[days - 1 - age] += 1
  }
  return buckets
}

interface MemoriesPanelProps {
  host: Host
  bank: string
  memories: MemoryItem[]
  total: number
  offset: number
  pageSize: number
  onOffsetChange: (next: number) => void
  includeSuperseded: boolean
  onToggleSuperseded: (next: boolean) => void
  tag: string | null
  onTagChange: (next: string | null) => void
  tags: { tag: string; count: number }[]
  onOpenChat: (sessionId: string) => void
  onSave: (text: string) => Promise<boolean>
  onPin: (memory: MemoryItem) => void
  onEdit: (memory: MemoryItem, text: string) => Promise<boolean>
  onDelete: (memory: MemoryItem) => void
  busy: boolean
  reportDirty: (delta: number) => void
}

interface Edit {
  original: MemoryItem
  text: string
}

function FactRow({
  memory,
  onPin,
  onEdit,
  onDelete,
  onOpenChat,
  busy,
  score,
  edit,
  setEdit,
}: {
  memory: MemoryItem
  onPin: (memory: MemoryItem) => void
  onEdit: (memory: MemoryItem, text: string) => Promise<boolean>
  onDelete: (memory: MemoryItem) => void
  onOpenChat: (sessionId: string) => void
  busy: boolean
  score?: number
  edit?: Edit
  setEdit: (edit: Edit | null, saved?: Edit) => void
}) {
  const superseded = memory.invalid_at != null

  return (
    <li
      className={`mem-ui-fact${memory.pinned ? ' pinned' : ''}${superseded ? ' superseded' : ''}`}
    >
      {edit ? (
        <form
          className="mem-ui-row"
          onSubmit={(e) => {
            e.preventDefault()
            const text = edit.text.trim()
            if (busy || superseded || text.length < 3) return
            void onEdit(edit.original, text).then((ok) => {
              if (ok) setEdit(null, edit)
            })
          }}
        >
          <Input
            value={edit.text}
            onChange={(text) => setEdit({ ...edit, text })}
            preserveCase
            aria-label="edit memory"
            className="mem-ui-flex1"
          />
          <Button type="submit" variant="primary" size="sm" disabled={busy || superseded}>
            save
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => setEdit(null)}
          >
            cancel
          </Button>
        </form>
      ) : (
        <p className="mem-ui-fact-text">{memory.text}</p>
      )}
      <div className="mem-ui-fact-meta">
        {score !== undefined ? (
          <span className="mem-ui-score">{score.toFixed(2)}</span>
        ) : null}
        {memory.entities.map((entity) => (
          <Badge key={entity}>{entity}</Badge>
        ))}
        {memory.tags.map((tag) => (
          <Chip key={tag}>#{tag}</Chip>
        ))}
        <span className="mem-ui-meta-note">
          {formatRelative(memory.created_at)}
          {memory.corroboration > 0 && ` · seen ×${memory.corroboration + 1}`}
          {memory.confidence === 'stated' && ' · saved explicitly'}
          {superseded && ' · superseded'}
        </span>
        {memory.source?.session_id ? (
          <button
            type="button"
            onClick={() => onOpenChat(memory.source?.session_id ?? '')}
            title="open the conversation this memory came from"
            className="mem-ui-fromchat"
          >
            <MessageSquare size={16} aria-hidden />
            from chat
          </button>
        ) : null}
        <span className="mem-ui-spacer" />
        <Button
          variant="icon"
          size="icon"
          onClick={() => onPin(memory)}
          disabled={busy || superseded}
          aria-label={memory.pinned ? 'unpin memory' : 'pin memory'}
          title={pinTitle(memory.pinned)}
        >
          {memory.pinned ? (
            <PinOff size={16} aria-hidden />
          ) : (
            <Pin size={16} aria-hidden />
          )}
        </Button>
        <Button
          variant="icon"
          size="icon"
          onClick={() => setEdit({ original: memory, text: memory.text })}
          disabled={busy || superseded || !!edit}
          aria-label="edit memory"
        >
          <Pencil size={16} aria-hidden />
        </Button>
        <Button
          variant="icon"
          size="icon"
          onClick={() => onDelete(memory)}
          disabled={busy || superseded}
          aria-label="delete memory"
          title="tombstone (leaves recall; stays on disk under show history)"
        >
          <Trash2 size={16} aria-hidden />
        </Button>
      </div>
    </li>
  )
}

export function MemoriesPanel({
  host,
  bank,
  memories,
  total,
  offset,
  pageSize,
  onOffsetChange,
  includeSuperseded,
  onToggleSuperseded,
  tag,
  onTagChange,
  tags,
  onOpenChat,
  onSave,
  onPin,
  onEdit,
  onDelete,
  busy,
  reportDirty,
}: MemoriesPanelProps) {
  const [draft, setDraft] = useState('')
  const [query, setQuery] = useState('')
  // The panel is keyed by bank. Rows can leave the current page or search.
  const [edits, setEdits] = useState(() => new Map<string, Edit>())
  const editFor = (id: string) => (edit: Edit | null, saved?: Edit) => {
    setEdits((current) => {
      if (saved && current.get(id) !== saved) return current
      const next = new Map(current)
      if (edit) next.set(id, edit)
      else next.delete(id)
      return next
    })
  }
  useDirtyDelta([...edits.values()].some((edit) => edit.text !== edit.original.text), reportDirty)
  useDirtyDelta(draft.trim().length > 0, reportDirty)

  const [submitted, setSubmitted] = useState<{ query: string } | null>(null)
  const search = useWorkerLive({
    iii: host.iii,
    handlerId: 'iii::memory-ui::search',
    sources: submitted ? [{ function_id: 'memory::on-item-changed', filters: { 'input.bank': { $eq: bank } } }] : [],
    fetch: async () => {
      if (!submitted) return null
      const { memories } = await recall(host, bank, submitted.query, 50)
      return { submitted, memories }
    },
  })
  const searchMode = submitted !== null
  const results = search.data && search.data.submitted === submitted ? search.data.memories : []
  const searching = searchMode && search.loading

  const page = Math.floor(offset / pageSize) + 1
  const pages = Math.max(1, Math.ceil(total / pageSize))

  const buckets = useMemo(
    () =>
      activityBuckets(
        memories.map((m) => m.created_at),
        30,
      ),
    [memories],
  )
  const capturedThisWeek = useMemo(
    () => buckets.slice(-7).reduce((a, b) => a + b, 0),
    [buckets],
  )
  const maxBucket = Math.max(1, ...buckets)

  return (
    <div className="mem-ui-stack">
      <p className="mem-ui-hint">
        one line per durable thing said in chat — captured automatically after
        each turn, each with the conversation it came from. a memory reaches the
        agent only when it matches the question being asked; rules are the
        always-on half.
      </p>

      {total > 0 ? (
        <div className="mem-ui-activity">
          <div className="mem-ui-bars" aria-hidden>
            {buckets.map((count, i) => (
              <span
                // biome-ignore lint/suspicious/noArrayIndexKey: fixed-size day series
                key={i}
                className={`mem-ui-bar${count > 0 ? ' on' : ''}`}
                style={{
                  height: `${count > 0 ? Math.max(15, Math.round((count / maxBucket) * 100)) : 6}%`,
                }}
              />
            ))}
          </div>
          <div className="mem-ui-activity-text">
            <span className="mem-ui-activity-count">
              {capturedThisWeek > 0
                ? `${capturedThisWeek} captured this week`
                : 'nothing captured this week'}
            </span>
            <span className="mem-ui-subhint">
              last 30 days · {total} total · chat and this page stay in sync
              live
            </span>
          </div>
        </div>
      ) : null}

      <form
        className="mem-ui-row"
        onSubmit={(e) => {
          e.preventDefault()
          const text = draft.trim()
          if (text.length < 3 || busy) return
          void onSave(text).then((ok) => {
            if (ok) setDraft((now) => (now === draft ? '' : now))
          })
        }}
      >
        <Input
          value={draft}
          onChange={setDraft}
          preserveCase
          placeholder="remember something..."
          aria-label="new memory"
          className="mem-ui-flex1"
        />
        <Button
          type="submit"
          variant="primary"
          size="sm"
          disabled={draft.trim().length < 3 || busy}
        >
          save
        </Button>
      </form>

      <form
        className="mem-ui-row"
        onSubmit={(e) => {
          e.preventDefault()
          if (!query.trim()) return
          setSubmitted({ query: query.trim() })
          search.refresh()
        }}
      >
        <Input
          value={query}
          onChange={(next) => {
            setQuery(next)
            if (!next.trim()) setSubmitted(null)
          }}
          preserveCase
          placeholder={`search ${total} memories (ranked recall)...`}
          aria-label="search memories"
          className="mem-ui-flex1"
        />
        <Button
          type="submit"
          variant="ghost"
          size="sm"
          disabled={!query.trim() || searching}
        >
          <Search size={16} aria-hidden />
          search
        </Button>
        {searchMode ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => {
              setQuery('')
              setSubmitted(null)
            }}
          >
            <X size={16} aria-hidden />
            clear
          </Button>
        ) : null}
      </form>

      {searchMode && search.error ? (
        <p role="alert">
          {search.error}
          <Button size="sm" variant="ghost" onClick={search.refresh}>retry</Button>
        </p>
      ) : searching ? (
        <small>Updating…</small>
      ) : null}

      {tags.length > 0 ? (
        <div className="mem-ui-row wrap">
          <span className={uiClasses.eyebrow}>Tags</span>
          {tags.map(({ tag: t, count }) => (
            <button
              key={t}
              type="button"
              onClick={() => onTagChange(tag === t ? null : t)}
              className={`mem-ui-tagbtn${tag === t ? ' active' : ''}`}
            >
              #{t} · {count}
            </button>
          ))}
          {tag ? (
            <Button variant="ghost" size="sm" onClick={() => onTagChange(null)}>
              clear
            </Button>
          ) : null}
        </div>
      ) : null}

      <div className="mem-ui-spread wrap">
        <span className="mem-ui-hint">
          {searchMode
            ? `${results.length} matches (top 50 by score)`
            : `${total} memories · page ${page}/${pages}`}
        </span>
        <div className="mem-ui-row">
          {!searchMode && pages > 1 ? (
            <span className="mem-ui-row tight">
              <Button
                variant="icon"
                size="icon"
                disabled={offset === 0}
                onClick={() => onOffsetChange(Math.max(0, offset - pageSize))}
                aria-label="previous page"
              >
                <ChevronLeft size={16} aria-hidden />
              </Button>
              <Button
                variant="icon"
                size="icon"
                disabled={offset + pageSize >= total}
                onClick={() => onOffsetChange(offset + pageSize)}
                aria-label="next page"
              >
                <ChevronRight size={16} aria-hidden />
              </Button>
            </span>
          ) : null}
          <Checkbox
            label="show history"
            checked={includeSuperseded}
            onChange={(e) => onToggleSuperseded(e.target.checked)}
          />
        </div>
      </div>

      {searchMode ? (
        results.length === 0 && (searching || search.error) ? null : results.length === 0 ? (
          <EmptyState
            title="nothing matched"
            description="recall matches on words and entity handles. try different terms or clear the search."
          />
        ) : (
          <ul className="mem-ui-fact-list">
            {results.map(({ memory, score }) => (
              <FactRow
                key={memory.id}
                memory={memory}
                score={score}
                onPin={onPin}
                onEdit={onEdit}
                onDelete={onDelete}
                onOpenChat={onOpenChat}
                busy={busy || !search.fresh || searching || !!search.error}
                edit={edits.get(memory.id)}
                setEdit={editFor(memory.id)}
              />
            ))}
          </ul>
        )
      ) : memories.length === 0 ? (
        <EmptyState
          title="nothing remembered yet"
          description="pick this bank in the chat composer, then just talk — say something durable ('our api port is 3111') and it appears here after the turn, linked to that conversation. or type one above."
        />
      ) : (
        <ul className="mem-ui-fact-list">
          {memories.map((memory) => (
            <FactRow
              key={memory.id}
              memory={memory}
              onPin={onPin}
              onEdit={onEdit}
              onDelete={onDelete}
              onOpenChat={onOpenChat}
              busy={busy}
              edit={edits.get(memory.id)}
              setEdit={editFor(memory.id)}
            />
          ))}
        </ul>
      )}
    </div>
  )
}
