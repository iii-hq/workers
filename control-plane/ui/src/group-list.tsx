import { Fragment, type ReactNode, useState } from 'react'
import type { Group, Under } from './confirm'
import { Button } from './held'
import { KIND_ICON } from './kinds'

const SHOWN = 6

/** "used by loja-api and Tests", each with the icon of what it is. */
function UnderLine({ text, who, more }: Under) {
  return (
    <span className="cp-grp-u">
      {text}
      {who.map((w, n) => {
        const Icon = KIND_ICON[w.kind]
        return (
          <Fragment key={w.id}>
            {n > 0 && (more > 0 ? ', ' : ' and ')}
            <span className="cp-grp-who">
              {' '}
              <Icon size={16} aria-hidden="true" />
              {w.name}
            </span>
          </Fragment>
        )
      })}
      {more > 0 && ` and ${more} more`}
    </span>
  )
}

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
            <li key={i.id} className={i.failed ? 'is-failed' : undefined}>
              <span className="cp-grp-i" aria-hidden="true">
                <Icon size={16} />
              </span>
              <span className="cp-grp-w">
                <b className="cp-ui-trunc">{i.name}</b>
                {i.under && <UnderLine {...i.under} />}
              </span>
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
