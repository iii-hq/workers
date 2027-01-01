// The one place on the check-and-deploy screen that concerns values: the names the compose file reads that iii cloud
// does not fill in by itself, as counts (never a list of twenty names), and the person's three ways out: set them in
// the review editor, skip the optional ones for now, or carry on. It locks nothing: the worker's check decides that.

import { Button, Input, Skeleton } from '@iii-dev/console-ui'
import { useState } from 'react'
import * as cl from './cloud'
import { cloudMissing, localMissing, valuesPlan } from './findings'
import { plainMessage, plural } from './model'
import { Dot, Mono } from './parts'
import type { ValueItem } from './types'
import type { ValuesRead } from './ValuesEditor'

/** Where the application starts: the stages a missing value can make fail. */
const APP_STAGES = new Set(['workers', 'healthcheck'])
/** The release command and the compose start run with the run's values too: a value may explain them, or the agent's part does. */
const COMMAND_STAGES = new Set(['release', 'compose_up', 'routes'])
const NO_WRITE = {
  api_key:
    "An API key can't write secrets and variables. Set them on iii cloud's website, or sign in with the browser.",
  role: "Changing production's secrets and variables takes Owner or Admin.",
} as const

/** At most this many required names are set in place, each with its own field; more go through "Set values". */
const INLINE = 2

/** A required name's own field: the value is typed here and goes to `values::save`; it is never kept past it. */
function RequiredField({
  item,
  env,
  disabled,
  onSave,
}: {
  item: ValueItem
  env: string
  disabled: boolean
  onSave: (item: ValueItem, value: string) => Promise<string | null>
}) {
  const [value, setValue] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  return (
    <div className="iii-cloud-cs-vfact">
      <p className="iii-cloud-cs-vline">
        <span>
          <Mono>{item.name}</Mono> {`has no value in ${env}`}
        </span>
      </p>
      <p className="iii-cloud-cs-sub">
        {item.containers.length ? `Read by ${item.containers.join(', ')}, with no default. ` : ''}
        {`Saved to ${env} only; your agent never sees it.`}
      </p>
      <p className="iii-cloud-cs-vneeds">
        <Dot tone="alert" />
        {`iii cloud needs a value before it deploys ${env}`}
      </p>
      <div className="iii-cloud-cs-field">
        <Input
          type="password"
          aria-label={`Value of ${item.name}`}
          placeholder="Paste the secret"
          value={value}
          onChange={setValue}
          autoComplete="off"
          spellCheck={false}
        />
        <Button
          size="sm"
          variant="secondary"
          disabled={disabled || busy || !value}
          onClick={() => {
            setBusy(true)
            void onSave(item, value)
              .then((failed) => {
                setError(failed)
                if (!failed) setValue('')
              })
              .finally(() => setBusy(false))
          }}
        >
          Save
        </Button>
      </div>
      {error ? (
        <p className="iii-cloud-cs-err" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  )
}

export function ValuesCard({
  env,
  read,
  onSet,
  onSave,
  onSkip,
  onRunWithout,
  onAll,
  failedAt,
  linesShown,
  skipping,
  count,
}: {
  /** The number the header says iii cloud lacks (`needsYou`): the card says the same. */
  count?: number
  /** The environment a deploy goes to: a required secret says it needs its value before this one deploys. */
  env: string
  read: ValuesRead
  /** The check's local run failed: "deploy without them" is not a thing to say then. */
  failedAt: { stage: string; label: string } | null
  /** The run's last lines are on this screen (its stop shows them): otherwise they are behind the local run's row. */
  linesShown: boolean
  /** A skip pressed elsewhere on the page is on its way: this card's own wait for it. */
  skipping: boolean
  /** "Set values": the review editor over these names (required first, then asked, then optional). */
  onSet: (names: string[]) => void
  /** A required name typed in its own field: `values::save`, then a new check; null when it went through, else why not. */
  onSave: (item: ValueItem, value: string) => Promise<string | null>
  /** `values::skip` for these names; resolves when it went through. */
  onSkip: (names: string[], skip: boolean) => Promise<void>
  /** "Run without them here": skip these names, then check (the check makes the title and the lock true again). */
  onRunWithout: (names: string[]) => Promise<void>
  /** "All names": the Secrets & variables screen. */
  onAll: () => void
}) {
  const [mine, setBusy] = useState(false)
  const busy = mine || skipping
  const v = read.data
  const plan = valuesPlan(v)
  const file = v?.manifest ?? 'the compose file'
  const toSet = [...plan.required, ...plan.asked, ...plan.local, ...plan.optional]
  // "Set values" writes to iii cloud: a name only this machine lacks has no field there, so its way on is the local one.
  const settable = [...plan.required, ...plan.asked, ...plan.optional]
  // What "Skip for now" may skip: never a required name; a name the run here lacks runs with an empty value.
  const skippable = plan.optional
  const noWrite = v && v.save !== 'ok' ? NO_WRITE[v.save] : null
  const skip = async (names: string[], on: boolean) => {
    setBusy(true)
    await onSkip(names, on)
    setBusy(false)
  }
  const unreadable = v?.cloud === 'unreadable'
  // No answer and no error (the read came back for another environment, or in a shape this page doesn't know): said.
  const noAnswer = !read.loading && !read.error && !v
  return (
    <cl.Panel
      id="iii-cloud-values"
      title="Secrets & variables"
      end={v && !unreadable ? <cl.Count>{count ?? plan.required.length + plan.asked.length}</cl.Count> : undefined}
      flush
      aria-label="Secrets & variables"
      role="region"
    >
      <div className="iii-cloud-cs-vals">
        {read.loading && !v ? (
          <div className="iii-cloud-cs-vskel" aria-busy="true">
            <Skeleton className="iii-cloud-cs-skel" />
            <Skeleton className="iii-cloud-cs-skel iii-cloud-cs-skel-short" />
            <Skeleton className="iii-cloud-cs-skel iii-cloud-cs-skel-btn" />
          </div>
        ) : read.error || unreadable || noAnswer ? (
          <cl.ReadError
            what="the names"
            detail={
              read.error
                ? plainMessage(read.error)
                : noAnswer
                  ? "iii cloud's answer was not this environment's names."
                  : "iii cloud's variables could not be read, so what is set is not known."
            }
            retry={read.refetch}
          />
        ) : (
          <>
            <div className="iii-cloud-cs-vtext">
              <p className="iii-cloud-cs-sub">Optional, except a secret iii cloud needs</p>
              {plan.required.length && plan.required.length <= INLINE
                ? plan.required.map((i) => (
                    <RequiredField key={i.name} item={i} env={env} disabled={!!noWrite} onSave={onSave} />
                  ))
                : null}
              {plan.required.length > INLINE ? (
                <div className="iii-cloud-cs-vfact">
                  <p className="iii-cloud-cs-vline">{cloudMissing(plan.required.length)}</p>
                  <p className="iii-cloud-cs-vnames">
                    {plan.required.map((i) => (
                      <Mono key={i.name}>{i.name}</Mono>
                    ))}
                  </p>
                  <p className="iii-cloud-cs-vneeds">
                    <Dot tone="alert" />
                    {`iii cloud needs a value before it deploys ${env}`}
                  </p>
                  <p className="iii-cloud-cs-sub">Set them, or leave them empty on purpose. They cannot be skipped.</p>
                </div>
              ) : null}
              {plan.asked.length ? (
                <div className="iii-cloud-cs-vfact">
                  <p className="iii-cloud-cs-vline">{`${plan.asked.length} your agent asked for`}</p>
                  {plan.asked.map((i) => (
                    <p key={i.name} className="iii-cloud-cs-sub">
                      <Mono>{i.name}</Mono>
                      {i.asked?.description ? `: ${i.asked.description}` : ''}
                    </p>
                  ))}
                </div>
              ) : null}
              {plan.local.length ? (
                <div className="iii-cloud-cs-vfact">
                  <p className="iii-cloud-cs-vline" data-tone="alert">
                    {localMissing(plan.local.length)}
                  </p>
                  <p className="iii-cloud-cs-vnames">
                    {plan.local.map((i) => (
                      <Mono key={i.name}>{i.name}</Mono>
                    ))}
                  </p>
                  <p className="iii-cloud-cs-sub">
                    The run here needs them in an env file of your folder, or skip them to run with an empty value.
                  </p>
                  <div className="iii-cloud-cs-acts">
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={busy}
                      onClick={() => {
                        setBusy(true)
                        void onRunWithout(plan.local.map((i) => i.name)).finally(() => setBusy(false))
                      }}
                    >
                      Run without them here
                    </Button>
                  </div>
                </div>
              ) : null}
              {plan.optional.length ? (
                <p className="iii-cloud-cs-vline">{`${plan.optional.length} optional, not set`}</p>
              ) : null}
              {plan.skipped.length ? (
                <p className="iii-cloud-cs-vline">
                  <span>
                    {toSet.length
                      ? `${plan.skipped.length} skipped for now`
                      : `Nothing to set. ${plural(plan.skipped.length, 'name')} skipped for now: ${env} runs without ${plan.skipped.length === 1 ? 'it' : 'them'}.`}
                  </span>
                  <button
                    type="button"
                    className="iii-cloud-linkbtn iii-cloud-small"
                    disabled={busy}
                    onClick={() =>
                      void skip(
                        plan.skipped.map((i) => i.name),
                        false,
                      )
                    }
                  >
                    Undo
                  </button>
                </p>
              ) : null}
              {plan.set.length ? <p className="iii-cloud-cs-vline">{`${plan.set.length} set`}</p> : null}
              {plan.offered.length ? (
                <p className="iii-cloud-cs-sub">{`${plan.offered.length} can come from your env files`}</p>
              ) : null}
              {!toSet.length && !plan.skipped.length ? (
                <p className="iii-cloud-cs-sub">{`Every name ${file} reads is set.`}</p>
              ) : null}
              {failedAt ? (
                // Values can explain a run only where the application starts; at any other stage they are not the cause.
                COMMAND_STAGES.has(failedAt.stage) && toSet.length ? (
                  <p className="iii-cloud-cs-sub">
                    {`The local run failed at ${failedAt.label}. If that command reads one of the names above, set it; otherwise it is your agent's.`}
                  </p>
                ) : APP_STAGES.has(failedAt.stage) && plan.optional.length ? (
                  <p className="iii-cloud-cs-sub">
                    The local run failed. If the application needs one of the names above, set it:{' '}
                    {linesShown ? "the run's last lines say which." : "open the local run's row below."}
                  </p>
                ) : !APP_STAGES.has(failedAt.stage) &&
                  !COMMAND_STAGES.has(failedAt.stage) &&
                  !plan.required.length &&
                  !plan.asked.length &&
                  !plan.local.length ? (
                  <p className="iii-cloud-cs-sub">{`The local run failed at ${failedAt.label}; values are not the cause.`}</p>
                ) : null
              ) : !plan.required.length && !plan.asked.length && plan.optional.length && !plan.local.length ? (
                <p className="iii-cloud-cs-sub">Optional ones can wait: you can deploy without them.</p>
              ) : null}
              {noWrite ? <p className="iii-cloud-cs-sub">{noWrite}</p> : null}
            </div>
            <div className="iii-cloud-cs-acts">
              {toSet.length ? (
                <>
                  {settable.length ? (
                    <Button
                      variant="secondary"
                      disabled={!!noWrite || busy}
                      onClick={() => onSet(toSet.map((i) => i.name))}
                    >
                      Set values
                    </Button>
                  ) : null}
                  {skippable.length ? (
                    <Button
                      variant="secondary"
                      // A skip only writes the worker's own store: an API key or a role may do it.
                      disabled={busy}
                      onClick={() =>
                        void skip(
                          skippable.map((i) => i.name),
                          true,
                        )
                      }
                    >
                      Skip for now
                    </Button>
                  ) : null}
                </>
              ) : null}
              <Button variant="ghost" size="sm" onClick={onAll}>
                All names
              </Button>
            </div>
          </>
        )}
      </div>
    </cl.Panel>
  )
}
