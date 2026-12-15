// The cloud's frame, presentational: the 56 px header and the 44 px scope tabs (canvas b01, b03, b10). What goes in
// them (the switchers, the menus, the counts) is the worker's own logic, passed in by `ProjectShell` (Sidebar.tsx).

import { IconButton, Kbd, SearchField, Tabs, TabsList, TabsTrigger, Wordmark } from '@iii-dev/console-ui'
import { X } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from 'react'
import { Count } from './parts'

/** The header: the mark and "Cloud" (a button to Home), the scope's `switchers`, then Find, Open in iii cloud, the bell and the account at the end. A phone keeps the mark, the switcher, the bell and the account. */
export function CloudHeader({
  narrow,
  held,
  onHome,
  switchers,
  find,
  open,
  bell,
  account,
  onClose,
}: {
  narrow: boolean
  /** A deployment waits for the person on another screen: the mark wears an amber dot. */
  held?: boolean
  /** None where there is no Home to go to (signed out): the mark is then a plain mark. */
  onHome?: () => void
  switchers: ReactNode
  find?: ReactNode
  /** The link to the same place in iii cloud's console (a phone has it in the account menu). */
  open?: ReactNode
  bell?: ReactNode
  account?: ReactNode
  /** Closes the pane, when the console gives the page one to close. */
  onClose?: () => void
}) {
  return (
    <header className="cl-head" data-narrow={narrow ? '' : undefined}>
      {onHome ? (
        <button
          type="button"
          className="cl-mark"
          aria-label={held ? 'Cloud, all projects. A deployment needs you' : 'Cloud, all projects'}
          onClick={onHome}
        >
          <Wordmark className="cl-mark-glyph" />
          {narrow ? null : <span className="cl-mark-word">Cloud</span>}
          {held ? <span className="cl-dot" data-tone="warn" aria-hidden /> : null}
        </button>
      ) : (
        <span className="cl-mark">
          <Wordmark className="cl-mark-glyph" />
          {narrow ? null : <span className="cl-mark-word">Cloud</span>}
        </span>
      )}
      <span className="cl-vsep" aria-hidden />
      <nav className="cl-switchers" aria-label="Location">
        {switchers}
      </nav>
      <span className="cl-head-fill" />
      {narrow ? null : find}
      {narrow ? null : open}
      {bell}
      {account}
      {onClose ? (
        <IconButton label="Close" variant="ghost" onClick={onClose}>
          <X />
        </IconButton>
      ) : null}
    </header>
  )
}

export type ScopeTab<T extends string> = { value: T; label: string; count?: ReactNode; tone?: 'warn' | 'alert' }

/** The scope tabs under the header: words only, a count at the end of a tab (amber when it needs the person); `end` is what sits at the row's end. They scroll sideways and keep the current one in view. */
export function ScopeTabs<T extends string>({
  label,
  tabs,
  value,
  onChange,
  end,
}: {
  label: string
  tabs: ScopeTab<T>[]
  value: T
  onChange: (v: T) => void
  end?: ReactNode
}) {
  const row = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const on = row.current?.querySelector('[aria-selected="true"], [data-active]')
    // Scroll the strip itself: scrollIntoView would also move the page.
    if (on instanceof HTMLElement && row.current) {
      const r = row.current
      r.scrollLeft = Math.max(
        0,
        r.scrollLeft +
          on.getBoundingClientRect().left -
          r.getBoundingClientRect().left -
          (r.clientWidth - on.offsetWidth) / 2,
      )
    }
  }, [value])
  return (
    <div className="cl-tabs">
      {/* Radix does not announce the tab already selected: a click on it (a deployment's record sits under Deployments) goes to its own route. */}
      {/* biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: the tabs inside carry the keyboard; this only hears their clicks */}
      <div
        className="cl-tabs-scroll"
        ref={row}
        onClick={(e) => {
          const hit = (e.target as Element).closest('[role=tab]')
          const i = hit ? [...(row.current?.querySelectorAll('[role=tab]') ?? [])].indexOf(hit) : -1
          if (i >= 0 && tabs[i]?.value === value) onChange(value)
        }}
      >
        <Tabs value={value} onValueChange={(v) => onChange(v as T)}>
          <TabsList variant="line" aria-label={label}>
            {tabs.map((t) => (
              <TabsTrigger key={t.value} value={t.value} icon={false}>
                {t.label}
                {t.count !== undefined ? <Count tone={t.tone}>{t.count}</Count> : null}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      </div>
      {end ? <div className="cl-tabs-end">{end}</div> : null}
    </div>
  )
}

export type FindItem = { key: string; label: string; sub?: string; group: string; run: () => void }

/**
 * `A` opens the mini chat's pill (its key hint). `/` inside a page: the page root's `onKeyDown` (never a window or document listener) focuses the page's own search
 * (`data-slash="own"`) else Find (`data-slash="find"`). It leaves the key alone in a field, in a dialog or a sheet
 * (the page behind a scrim does not take focus), and in any other pane, which this root never hears.
 */
export function onSlash(e: KeyboardEvent<HTMLElement>) {
  if ((e.key !== '/' && e.key !== 'a') || e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return
  const t = e.target as HTMLElement
  if (/^(input|textarea|select)$/i.test(t.tagName) || t.isContentEditable) return
  const modal = '[role=dialog],[role=alertdialog],[aria-modal=true]'
  if (t.closest(modal) || e.currentTarget.querySelector(modal) || document.querySelector(modal)) return
  if (e.key === 'a') {
    const pill = e.currentTarget.querySelector<HTMLElement>('.iii-cloud-mini-pill')
    if (!pill) return
    e.preventDefault()
    pill.click()
    return
  }
  const owner = e.currentTarget.querySelector('[data-slash=own]') ?? e.currentTarget.querySelector('[data-slash=find]')
  const input = owner?.matches('input') ? owner : owner?.querySelector('input')
  if (!(input instanceof HTMLElement)) return
  e.preventDefault()
  input.focus()
}

/** Find in the header: a search field that lists matches (projects, environments, deployments) under it; `/` focuses it when the page has no search of its own (see `onSlash`). */
export function Find({ items }: { items: FindItem[] }) {
  const [q, setQ] = useState('')
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  const word = q.trim().toLowerCase()
  const hits = word ? items.filter((i) => `${i.label} ${i.sub ?? ''}`.toLowerCase().includes(word)).slice(0, 8) : []
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: focus leaving the box closes its list
    <div
      className="cl-find"
      data-slash="find"
      ref={box}
      onFocus={() => setOpen(true)}
      onBlur={(e) => {
        if (!box.current?.contains(e.relatedTarget as Node | null)) setOpen(false)
      }}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          setQ('')
          ;(e.target as HTMLElement).blur()
        }
      }}
    >
      <SearchField
        aria-label="Find a project, deployment or name"
        placeholder="Find a project, deployment or name"
        value={q}
        onChange={setQ}
      />
      <Kbd className="cl-find-key">/</Kbd>
      {open && word ? (
        <ul className="cl-find-list" aria-label="Matches">
          {hits.length ? (
            hits.map((h) => (
              <li key={h.key}>
                <button
                  type="button"
                  onClick={() => {
                    setQ('')
                    setOpen(false)
                    h.run()
                  }}
                >
                  <span className="cl-find-name">{h.label}</span>
                  <span className="cl-find-sub">{[h.group, h.sub].filter(Boolean).join(' · ')}</span>
                </button>
              </li>
            ))
          ) : (
            <li className="cl-find-none">{`Nothing matches "${q.trim()}"`}</li>
          )}
        </ul>
      ) : null}
    </div>
  )
}
