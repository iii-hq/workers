import { Button, type Host } from '@iii-dev/console-ui'
import { errorCode } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { type CSSProperties, Fragment, useCallback, useEffect, useRef, useState } from 'react'
import {
  type Account,
  evenUse,
  type Family,
  familiesOf,
  levelOf,
  noteOf,
  resets,
  usedNow,
  type Window,
  withReadings,
} from './limits'

/**
 * How much of each account's plan is used and when it is back. What the harness knows
 * already is shown by itself; the providers are asked only when somebody presses.
 */
export function PlanLimits({ host }: { host: Host }) {
  // The times are written as the console's settings say.
  useDateTimeFormat()
  const [families, setFamilies] = useState<Family[] | null>(null)
  const [failed, setFailed] = useState(false)
  const [reading, setReading] = useState(false)
  const [now, setNow] = useState(Date.now)
  const busy = useRef(false)

  const look = useCallback(async () => {
    const known = familiesOf(await host.iii.call('harness::accounts::list', {}))
    setNow(Date.now())
    setFamilies(known)
    return known
  }, [host])

  useEffect(() => {
    look().catch((why) => {
      // Without a harness there are no accounts, and so nothing to say about them.
      if (errorCode(why)?.toLowerCase() !== 'function_not_found') setFailed(true)
    })
    // Only the words move on; nobody is asked.
    const clock = setInterval(() => setNow(Date.now()), 30_000)
    return () => clearInterval(clock)
  }, [look])

  const read = async () => {
    if (busy.current) return
    busy.current = true
    setReading(true)
    try {
      const known = await look()
      const answer = await host.iii.call('harness::accounts::usage::read', { refresh: true })
      setFamilies(withReadings(known, answer))
      setFailed(false)
    } catch {
      setFailed(true)
    } finally {
      busy.current = false
      setNow(Date.now())
      setReading(false)
    }
  }

  const accounts = (families ?? []).flatMap((family) => family.accounts.map((account) => ({ family, account })))
  if (accounts.length === 0 && !failed) return null
  return (
    <section className="usage-ui-limits" aria-label="Plan limits" aria-busy={reading}>
      <header>
        <h2>Plan limits</h2>
        <Button size="sm" variant="secondary" aria-disabled={reading} onClick={() => void read()}>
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
