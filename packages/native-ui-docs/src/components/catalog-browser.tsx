'use client'

import { Search, X } from '@iii-workers/icons'
import { type ReactNode, useDeferredValue, useState } from 'react'
import type { Hue } from '@/lib/hues'

export interface CatalogItem {
  name: string
  /** Lowercase words the search matches (name, group, summary, props, events). */
  keywords: string
  card: ReactNode
}

export interface CatalogGroup {
  id: string
  title: string
  hue: Hue
  icon: ReactNode
  /** What the group is for, in a few words. */
  verb: string
  items: CatalogItem[]
}

/** The catalogue's cards by group, with a search and a group filter (both narrow what shows; nothing reloads). */
export function CatalogBrowser({ groups }: { groups: CatalogGroup[] }) {
  const [query, setQuery] = useState('')
  const [group, setGroup] = useState<string | null>(null)
  const q = useDeferredValue(query.trim().toLowerCase())
  const words = q ? q.split(/\s+/) : []
  const matches = (item: CatalogItem) => words.every((w) => item.keywords.includes(w))
  const total = groups.reduce((n, g) => n + g.items.length, 0)
  const shown = groups
    .filter((g) => group === null || g.id === group)
    .reduce((n, g) => n + g.items.filter(matches).length, 0)

  return (
    <div className="catalog">
      <div className="catalog-bar">
        <label className="catalog-search">
          <Search size={15} aria-hidden />
          <span className="sr-only">Search the components</span>
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={`Search ${total} components, props and events`}
            autoComplete="off"
            spellCheck={false}
          />
          {query ? (
            <button type="button" className="catalog-clear" aria-label="Clear the search" onClick={() => setQuery('')}>
              <X size={14} aria-hidden />
            </button>
          ) : null}
        </label>
        <fieldset className="catalog-groups">
          <legend className="sr-only">Group</legend>
          <button type="button" aria-pressed={group === null} onClick={() => setGroup(null)}>
            All
          </button>
          {groups.map((g) => (
            <button
              key={g.id}
              type="button"
              className={`h-${g.hue}`}
              aria-pressed={group === g.id}
              onClick={() => setGroup(g.id)}
            >
              {g.title}
            </button>
          ))}
        </fieldset>
      </div>
      <p className="catalog-count" aria-live="polite">
        {shown === total ? `${total} components` : `${shown} of ${total} components`}
      </p>
      {groups.map((g) => {
        const visible = group === null || g.id === group
        const count = g.items.filter(matches).length
        return (
          <section
            key={g.id}
            className={`catalog-group h-${g.hue}`}
            aria-labelledby={`group-${g.id}`}
            hidden={!visible || count === 0}
          >
            <h2 id={`group-${g.id}`} className="catalog-group-title">
              {g.icon}
              {g.title}
              <span className="catalog-group-count">{count}</span>
            </h2>
            <p className="catalog-group-verb">{g.verb}</p>
            <ul className="spec-grid">
              {g.items.map((item) => (
                <li key={item.name} hidden={!matches(item)}>
                  {item.card}
                </li>
              ))}
            </ul>
          </section>
        )
      })}
      {shown === 0 ? (
        <p className="catalog-empty">
          No component matches “{query.trim()}”.{' '}
          <button
            type="button"
            className="catalog-reset"
            onClick={() => {
              setQuery('')
              setGroup(null)
            }}
          >
            Show them all
          </button>
        </p>
      ) : null}
    </div>
  )
}
