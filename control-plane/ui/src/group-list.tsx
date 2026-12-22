import { type ReactNode, useState } from 'react'
import type { Group } from './confirm'
import { Button } from './held'
import { KIND_ICON } from './kinds'

const SHOWN = 6

/** What an action does to a group of things, by name. `whole`: all of them at once, in a list that scrolls. */
export function GroupList({ effect, n, word, port, items, whole = false, children }: Omit<Group, 'key'> & { whole?: boolean; children?: ReactNode }) {
  const [all, setAll] = useState(whole)
  const shown = all ? items : items.slice(0, SHOWN)
  return (
    <section className={`cp-grp is-${effect} ${whole ? 'is-whole' : ''}`} aria-label={`${n} ${word}${port != null ? ` :${port}` : ''}`}>
      <div className="cp-grp-n">
        <b>{n}</b>
        {word}
        {port != null && <span className="cp-ui-mono">:{port}</span>}
        {children}
      </div>
      <ul>
        {shown.map((i) => {
          const Icon = KIND_ICON[i.kind]
          return (
            <li key={i.id}>
              <span className="cp-grp-i" aria-hidden="true">
                <Icon size={16} />
              </span>
              <b className="cp-ui-trunc">{i.name}</b>
              <span className={`cp-ui-faint ${i.port != null ? 'cp-ui-mono' : ''}`}>{i.port != null ? `:${i.port}` : i.note}</span>
            </li>
          )
        })}
      </ul>
      {items.length > shown.length && (
        <Button size="sm" variant="ghost" onClick={() => setAll(true)}>
          {`${items.length - shown.length} more`}
        </Button>
      )}
    </section>
  )
}
