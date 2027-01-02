import { Button, Eyebrow, type Host, ShadcnInput, Skeleton } from '@iii-dev/console-ui'
import { BadgeCheck, ChevronRight, Puzzle } from '@iii-workers/icons'
import { type KeyboardEvent, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { errorText, kitsApi } from './api'
import type { KitOverview, KitsRoute } from './KitsView'
import { BackButton } from './parts'
import { type Origin, resultsLabel } from './registry'
import { Release } from './Release'

const reference = /^([a-z0-9][a-z0-9-]*\/[a-z0-9][a-z0-9-]*)(?:@(\S+(?:\s+\S+)*))?$/

function highlight(text: string, term: string) {
  const start = text.toLowerCase().indexOf(term.toLowerCase())
  if (!term || start < 0) return text
  const end = start + term.length
  return <>{text.slice(0, start)}<strong>{text.slice(start, end)}</strong>{text.slice(end)}</>
}

export function Catalog({ host, listing, updating, initial, entry, refresh, onRoute }: {
  entry: KitsRoute
  host: Host
  listing: KitOverview | null
  updating: boolean
  initial?: Origin
  refresh: () => void
  onRoute: (route: KitsRoute) => void
}) {
  const [query, setQuery] = useState(initial?.query ?? '')
  const [page, setPage] = useState(initial?.page)
  const [request, setRequest] = useState<{ cursor?: string } | null>(initial?.page ? null : {})
  const [failure, setFailure] = useState<string>()
  const [detail, setDetail] = useState(initial?.detail)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const field = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const help = useId()
  const term = query.trim()
  const direct = reference.exec(term)
  const installed = new Map(listing?.kits.map(k => [k.kit, k.version]))
  const same = !!direct && installed.has(direct[1]) && (!direct[2] || installed.get(direct[1]) === direct[2])
  const restore = useRef(initial?.focus)
  const firstAdded = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (!firstAdded.current) return
    rows().find(row => row.dataset.result === firstAdded.current)?.focus()
    firstAdded.current = undefined
  }, [page])
  // Track navigation immediately, even when planning defers showing the new entry.
  const activeEntry = useRef<KitsRoute | null>(entry)
  useLayoutEffect(() => {
    activeEntry.current = entry
    return () => { activeEntry.current = null }
  }, [entry])
  const rows = () => Array.from(list.current?.querySelectorAll<HTMLButtonElement>('[data-result]') ?? [])
  const focused = useRef(false)
  useEffect(() => {
    if (detail) {
      focused.current = false
      return
    }
    if (focused.current) return
    focused.current = true
    ;(rows().find(row => row.dataset.result === restore.current) ?? field.current)?.focus()
  }, [detail])

  useEffect(() => {
    if (!request) return
    let current = true
    const timer = window.setTimeout(() => {
      kitsApi(host).search(term, request.cursor).then(next => {
        if (!current) return
        if (request.cursor) firstAdded.current = next.kits[0]?.id
        setPage(previous => {
          if (!previous || !request.cursor) return next
          const all = new Map([...previous.kits, ...next.kits].map(k => [k.id, k]))
          return { ...next, kits: Array.from(all.values()) }
        })
        setRequest(null)
      }, reason => {
        if (!current) return
        setFailure(errorText(reason))
        setRequest(null)
      })
    }, term && !request.cursor ? 250 : 0)
    return () => { current = false; window.clearTimeout(timer) }
  }, [host, term, request])

  // A new palette/chat action can target an already mounted catalog.
  const shownEntry = useRef(entry)
  useEffect(() => {
    if (shownEntry.current === entry || busy) return
    shownEntry.current = entry
    restore.current = undefined
    setDetail(undefined)
    change(initial?.query ?? '')
  }, [entry, initial, busy])
  const change = (value: string) => {
    if (busy) return
    setQuery(value)
    setPage(undefined)
    setFailure(undefined)
    setError(null)
    setRequest({})
    field.current?.focus()
  }
  const pending = (id: string, version?: string) => version && listing?.pending.find(
    p => p.kind === 'install' && p.kit === id && p.to === version && Date.parse(p.expires_at) > Date.now(),
  )
  const review = async (id: string, version?: string) => {
    if (busy || updating) return
    const origin = { query, page, detail: detail && { id, version }, focus: detail ? id : undefined }
    const existing = pending(id, version)
    if (existing) {
      onRoute({ view: 'plan', planId: existing.plan_id, origin })
      return
    }
    setBusy(true)
    setError(null)
    try {
      const result = await kitsApi(host).download(version ? `${id}@${version}` : id)
      if (!activeEntry.current) return
      refresh()
      if (activeEntry.current !== entry) return
      if (result.plan) onRoute({ view: 'plan', planId: result.plan.plan_id, origin })
      else if (result.status === 'up_to_date') onRoute({ view: 'kit', kit: result.kit, origin: { query, page } })
      else setError(result.message)
    } catch (reason) {
      if (activeEntry.current === entry) setError(`Unable to plan the install: ${errorText(reason)}`)
    } finally {
      setBusy(false)
    }
  }
  const shortcut = () => {
    if (!direct || busy) return
    if (same) onRoute({ view: 'kit', kit: direct[1], origin: { query, page } })
    else void review(direct[1], direct[2])
  }
  const navigate = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing || busy) return
    const items = rows()
    const index = items.indexOf(event.currentTarget as HTMLButtonElement)
    if (event.key === 'ArrowDown') items[index + 1]?.focus()
    else if (event.key === 'ArrowUp' && index >= 0) (items[index - 1] ?? field.current)?.focus()
    else if (event.key === 'Enter' && index < 0) {
      if (direct) shortcut()
      else items[0]?.click()
    } else if (event.key === 'Escape' && query) change('')
    else return
    event.preventDefault()
    event.stopPropagation()
  }
  if (detail) return <Release host={host} {...detail} installed={installed.get(detail.id)}
    busy={busy} updating={updating} error={error} clearError={() => setError(null)} pending={version => !!pending(detail.id, version)}
    backLabel={resultsLabel(query)} back={() => {
      if (busy) return
      restore.current = detail.id
      setDetail(undefined)
      setError(null)
    }} review={version => void review(detail.id, version)} />

  const kits = page?.kits ?? []
  const cursor = page?.pagination.has_more ? page.pagination.next_cursor ?? undefined : undefined
  const groups = [
    { label: 'Available', entries: kits.filter(k => !installed.has(k.id)) },
    { label: 'Already installed', entries: kits.filter(k => installed.has(k.id)) },
  ]
  return (
    <div className="dir-ui-kit-screen dir-catalog">
      <header className="dir-ui-kit-head">
        <div className="dir-ui-kit-head-top">
          <BackButton onClick={() => onRoute({ view: 'home' })} />
          <h2 className="dir-ui-kit-title">Install kit</h2>
        </div>
        <ShadcnInput ref={field} type="search" aria-label="Search the registry" aria-describedby={help}
          placeholder="Search or paste author/kit@version" readOnly={busy} value={query} spellCheck={false}
          autoComplete="off" onChange={e => change(e.currentTarget.value)} onKeyDown={navigate} />
        <div id={help} className={error ? 'dir-field-error' : 'dir-ui-kit-fine'} role={error ? 'alert' : undefined}>
          {error ?? 'Search by name, author or topic, or paste author/kit with an optional @version.'}
        </div>
      </header>
      <div className="dir-ui-kit-scroll" ref={list}>
        {direct ? <button type="button" className="dir-lib-row dir-result" data-result="direct" onKeyDown={navigate}
          disabled={busy || (updating && !same)} onClick={shortcut}>{busy ? 'Planning…' : same ? 'Open installed kit' : 'Review install'} · {term}</button> : null}
        <div role="status" className="dir-ui-kit-fine">{request ? 'Searching the registry…' : kits.length ? `${kits.length} loaded` : ''}</div>
        {groups.map(({label, entries}) => entries.length ? <section key={label} aria-label={label}>
          <Eyebrow as="div">{label} ({entries.length})</Eyebrow>
          {entries.map(k => {
            const tag = term && k.tags.find(t => t.toLowerCase().includes(term.toLowerCase()))
            return <button type="button" className="dir-lib-row dir-result" key={k.id} data-result={k.id} disabled={busy}
              onKeyDown={navigate} onClick={() => { setError(null); setDetail({ id: k.id }) }}>
              <Puzzle aria-hidden />
              <span className="dir-result-body">
                <span>{highlight(k.id, term)} {k.author.verified ? <BadgeCheck aria-label="verified author" /> : null}
                  <span className="dir-ui-kit-version">{k.version}</span></span>
                {k.description ? <span>{highlight(k.description, term)}</span> : null}
                <span className="dir-ui-kit-fine">{k.counts.agents} agents · {k.counts.skills} skills · {k.counts.workers} workers
                  {tag ? <> · Tag: {highlight(tag, term)}</> : null}
                  {installed.has(k.id) ? ` · Installed ${installed.get(k.id)}` : null}</span>
              </span>
              <ChevronRight aria-hidden />
            </button>
          })}
        </section> : null)}
        {request ? <div aria-hidden><Skeleton /><Skeleton /><Skeleton /></div> : failure ? (
          <div role="alert">Kit search is unavailable. {failure}
            <p>Paste author/kit above to go straight to review.</p>
            <Button variant="ghost" onClick={() => { setFailure(undefined); setRequest({ cursor }) }}>Try again</Button>
          </div>
        ) : cursor ? <Button variant="ghost" onClick={() => setRequest({ cursor })}>Load more</Button> :
          !kits.length && !direct ? <div role="status">{term ? `No kits found for “${term}”` : 'No kits found'}
            {term ? <Button variant="ghost" onClick={() => change('')}>Clear search</Button> : null}
          </div> : null}
      </div>
    </div>
  )
}
