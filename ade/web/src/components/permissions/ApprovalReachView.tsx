import type { ApprovalReach } from '@/types/iii-agent-event'

const REST = /^and \d+ more$/
const FAR = ['delete', 'write', 'io', 'connect', 'unknown', 'observe', 'read']

/**
 * What a call touches, in as few lines as it takes: the most far-reaching
 * first, and the things of one worker that the same happens to on one line.
 */
export function touchLines(
  touches: NonNullable<ApprovalReach['touches']>,
): { text: string; warn?: boolean }[] {
  const lines = new Map<string, { kind: string; text: string; of: string[] }>()
  for (const { kind, text } of touches) {
    const [, verb, what, rest] =
      /^(reads|changes|deletes) (.+?)( of .+)$/.exec(text) ?? []
    const key = verb ? `${verb}${rest}` : text
    const line = lines.get(key)
    if (line) line.of.push(what)
    else lines.set(key, { kind, text, of: verb ? [what] : [] })
  }
  return [...lines]
    .sort(
      ([, a], [, b]) =>
        Number(REST.test(a.text)) - Number(REST.test(b.text)) ||
        FAR.indexOf(a.kind) - FAR.indexOf(b.kind),
    )
    .map(([key, { kind, text, of }]) => ({
      text:
        of.length > 1
          ? key.replace(' of ', ` ${new Intl.ListFormat('en').format(of)} of `)
          : text,
      warn: kind === 'unknown',
    }))
}

/**
 * What a held call can touch, for the one who decides: the call itself, and
 * from then on each worker that it starts. The engine worked it out from what
 * the functions do, so it does not depend on what the agent says.
 */
export function ApprovalReachView({ reach }: { reach?: ApprovalReach }) {
  const grants = reach?.grants ?? []
  const touches = reach?.touches
  if (!reach || (grants.length === 0 && !touches)) return null
  // That a start of workers is not described is no news beside what they may do.
  const own = (touches ?? []).filter(
    (touch) => grants.length === 0 || touch.kind !== 'unknown',
  )
  return (
    <div className="flex flex-col gap-2" data-approval-reach="">
      {grants.map((grant) => (
        <section
          key={grant.worker}
          aria-label={`What ${grant.worker} may do`}
          className="flex flex-col gap-1 rounded-md border border-edge px-3 py-2"
        >
          <p className="font-inter text-body text-ink">
            Starts <span className="font-mono">{grant.worker}</span>
            {grant.limited ? ', which from then on may only' : ''}
          </p>
          {grant.limited ? (
            <Lines
              lines={
                grant.may.length > 0
                  ? grant.may.map((text) => ({ text }))
                  : [{ text: 'use what is its own' }]
              }
            />
          ) : (
            <p className="font-inter text-body text-warn">
              It has no limit: it may touch everything.
            </p>
          )}
        </section>
      ))}
      {own.length > 0 ? (
        <section
          aria-label="What this call can touch"
          className="flex flex-col gap-1"
        >
          <p className="font-inter text-body text-ink">This call</p>
          <Lines lines={touchLines(own)} />
        </section>
      ) : null}
      {touches?.length === 0 && grants.length === 0 ? (
        <p className="font-inter text-body text-ink">
          This call touches nothing outside of itself.
        </p>
      ) : null}
    </div>
  )
}

function Lines({ lines }: { lines: { text: string; warn?: boolean }[] }) {
  return (
    <ul className="flex list-disc flex-col gap-0.5 pl-5 font-inter text-body">
      {lines.map((line) => (
        <li
          key={line.text}
          className={line.warn ? 'text-warn' : 'text-ink-faint'}
        >
          {line.text}
        </li>
      ))}
    </ul>
  )
}
