import { Button, type Host } from '@iii-dev/console-ui'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { type CSSProperties, Fragment, useEffect, useRef, useState } from 'react'
import { followLimits, NOTHING_YET } from './follow'
import { type Account, evenUse, levelOf, noteOf, resets, usedNow, type Window } from './limits'

/**
 * How much of each account's plan is used and when it is back. What the harness knows
 * is shown by itself, and so is what changes; the providers are asked only when somebody presses.
 */
export function PlanLimits({ host }: { host: Host }) {
  // The times are written as the console's settings say.
  useDateTimeFormat()
  const [limits, setLimits] = useState(NOTHING_YET)
  const [now, setNow] = useState(Date.now)
  const readNow = useRef(() => {})

  useEffect(() => {
    const following = followLimits(host.iii, (next) => {
      setNow(Date.now())
      setLimits(next)
    })
    readNow.current = following.readNow
    // Only the words move on; nobody is asked.
    const clock = setInterval(() => setNow(Date.now()), 30_000)
    return () => {
      clearInterval(clock)
      following.stop()
    }
  }, [host])

  const { families, reading } = limits
  const failed = limits.unlisted || limits.unread
  const accounts = (families ?? []).flatMap((family) => family.accounts.map((account) => ({ family, account })))
  if (accounts.length === 0 && !failed) return null
  return (
    <section className="usage-ui-limits" aria-label="Plan limits" aria-busy={reading}>
      <header>
        <h2>Plan limits</h2>
        <Button size="sm" variant="secondary" aria-disabled={reading} onClick={() => readNow.current()}>
          {reading ? 'Reading…' : 'Read now'}
        </Button>
      </header>
      <p role="status" className="usage-ui-note">
        {failed ? 'The limits could not be read just now.' : null}
      </p>
      <ul>
        {accounts.map(({ family, account }) => (
          <AccountLimits key={`${family.id} ${account.id}`} account={account} now={now} />
        ))}
      </ul>
    </section>
  )
}

function AccountLimits({ account, now }: { account: Account; now: number }) {
  const note = noteOf(account, now)
  return (
    <li>
      <h3>{account.name}</h3>
      {account.reading && account.reading.windows.length > 0 ? (
        <dl>
          {account.reading.windows.map((window, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: two windows may have one name.
            <Fragment key={at}>
              <dt>{window.label}</dt>
              <WindowUse window={window} now={now} />
            </Fragment>
          ))}
        </dl>
      ) : null}
      {note ? <p className="usage-ui-note">{note}</p> : null}
    </li>
  )
}

/** How much is used, a line where even use would be, and when the window is back. */
function WindowUse({ window, now }: { window: Window; now: number }) {
  const used = usedNow(window, now)
  const even = evenUse(window, now)
  const places = { '--used': `${used ?? 0}%`, '--even': `${even ?? 0}%` } as CSSProperties
  return (
    <dd>
      <strong>{used === null ? 'Unknown' : `${used}%`}</strong>
      <span aria-hidden className="usage-ui-limit" data-level={levelOf(used ?? 0)} style={places}>
        <i />
        {even === null ? null : <b />}
      </span>
      <span className="usage-ui-note">{resets(window, now)}</span>
    </dd>
  )
}
