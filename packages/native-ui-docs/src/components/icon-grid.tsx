'use client'

import { ICONS } from '@iii-dev/native-ui-web/icons'
import { Search } from '@iii-workers/icons'
import { useDeferredValue, useState } from 'react'

const norm = (s: string) => s.toLowerCase().replace(/[\s_-]+/g, '')

/** The catalogue's icons, searchable by name; a click copies the name. */
export function IconGrid({ names }: { names: string[] }) {
  const [query, setQuery] = useState('')
  const [copied, setCopied] = useState<string | null>(null)
  const q = norm(useDeferredValue(query))
  const shown = q ? names.filter((n) => norm(n).includes(q)) : names
  return (
    <div>
      <label className="icon-search">
        <Search size={16} aria-hidden />
        <span className="sr-only">Search the icons</span>
        <input
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={`Search ${names.length} icons`}
          autoComplete="off"
          spellCheck={false}
          data-testid="icon-search"
        />
        <span className="icon-count" aria-live="polite">
          {shown.length === names.length ? `${names.length} icons` : `${shown.length} of ${names.length}`}
        </span>
      </label>
      {shown.length ? (
        <ul className="icon-grid">
          {shown.map((name) => {
            const Icon = ICONS[name]
            return (
              <li key={name}>
                <button
                  type="button"
                  className="icon-tile"
                  data-copied={copied === name || undefined}
                  title={`Copy "${name}"`}
                  onClick={() => {
                    navigator.clipboard?.writeText(name).then(
                      () => {
                        setCopied(name)
                        setTimeout(() => setCopied((c) => (c === name ? null : c)), 1200)
                      },
                      () => {},
                    )
                  }}
                >
                  {Icon ? <Icon size={22} strokeWidth={1.75} aria-hidden /> : null}
                  <span className="icon-tile-name">{copied === name ? 'Copied' : name}</span>
                </button>
              </li>
            )
          })}
        </ul>
      ) : (
        <p className="icon-empty">No icon matches “{query}”.</p>
      )}
    </div>
  )
}
