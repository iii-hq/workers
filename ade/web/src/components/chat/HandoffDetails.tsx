import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Fact, FactList } from '@/components/ui/FactCard'
import { CardHighlight } from '@/components/ui/Surface'
import { errText } from '@/lib/errors'
import {
  type EarlierPart,
  type Handover,
  type LeftBehind,
  readEarlierPart,
} from '@/lib/sessions/handover'
import { CopyMessageButton } from './CopyMessageButton'

type Earlier = NonNullable<Handover['earlier']>

export const counted = (n: number, one: string) =>
  `${n.toLocaleString()} ${one}${n === 1 ? '' : 's'}`

const amount = (part: { messages: number; calls: number }) =>
  `${counted(part.messages, 'message')} and ${counted(part.calls, 'call')}`

/** What stays with the old agent, each as a sentence names it. */
export function leftBehindWords(
  kinds: LeftBehind[],
  profile?: string,
): string[] {
  const words: Record<LeftBehind, string> = {
    profile: profile ? `the profile ${profile}` : 'the profile',
    instructions: 'the instructions',
    skills: 'the skills',
    hooks: 'the hooks',
  }
  return kinds.map((kind) => words[kind])
}

/** What a handover's line opens to: how much the new agent got, what did not
 * go along, and the text itself on demand. */
export function HandoffDetails({
  handover,
  source,
  target,
  sentence,
  sessionId,
}: {
  handover: Handover
  /** The two agents' names. */
  source: string
  target: string
  sentence: string
  sessionId?: string
}) {
  const { state, leftBehind, approvalsEnded } = handover
  // With nothing before the move, the harness's sentence says so.
  const earlier =
    handover.earlier &&
    handover.earlier.messages +
      handover.earlier.calls +
      handover.earlier.leftOut
      ? handover.earlier
      : undefined
  const { notBroughtBack, permissions } = handover
  const showSentence = state === 'failed' || (state === 'done' && !earlier)
  const showMode =
    permissions && !(showSentence && sentence.includes(permissions))
  const showBack = notBroughtBack && !(state === 'done' && !earlier && sentence)
  const hasFacts =
    earlier !== undefined ||
    leftBehind.length > 0 ||
    approvalsEnded ||
    showBack ||
    showMode
  return (
    <div className="flex min-w-0 flex-col gap-2 text-sm leading-relaxed text-ink-faint">
      {state === 'handing_over' ? (
        <p className="text-pretty">
          Done once {target} has read the earlier messages.
          {earlier ? null : ' It gets them with a message from you.'}
        </p>
      ) : null}
      {/* Whether the earlier messages still come after a failure is in the
          harness's sentence alone. */}
      {showSentence ? (
        <p className="text-pretty wrap-anywhere">{sentence}</p>
      ) : null}
      {hasFacts ? (
        <FactList>
          {earlier ? (
            <>
              {/* Handed out is not read: only `done` says it read them. */}
              <Fact
                label={
                  state === 'done' ? `${target} got` : `Given to ${target}`
                }
              >
                {amount(earlier)}
              </Fact>
              <Fact label="Left out for size">
                {earlier.leftOut > 0
                  ? counted(earlier.leftOut, 'item')
                  : 'Nothing'}
              </Fact>
            </>
          ) : null}
          {leftBehind.length > 0 ? (
            <Fact label={`Stayed with ${source}`}>
              {leftBehindWords(leftBehind, handover.oldAgent.profile).join(
                ', ',
              )}
            </Fact>
          ) : null}
          {showBack ? (
            <Fact label={`Not restored in ${target}`}>
              {leftBehindWords(
                notBroughtBack.kinds,
                notBroughtBack.profile,
              ).join(', ')}
            </Fact>
          ) : null}
          {showMode ? <Fact label="Permissions">{permissions}</Fact> : null}
          {approvalsEnded ? (
            <Fact label="Always allowed">
              What you had always allowed in this chat has ended
            </Fact>
          ) : null}
        </FactList>
      ) : null}
      {sessionId && earlier?.beforeEntryId ? (
        <EarlierText
          // Each new turn gives the agent the text anew, up to its own entry.
          key={earlier.beforeEntryId}
          sessionId={sessionId}
          beforeEntryId={earlier.beforeEntryId}
          given={earlier}
          target={target}
        />
      ) : null}
    </div>
  )
}

type Read =
  | { status: 'idle' | 'reading' | 'empty' }
  | { status: 'failed'; message: string }
  | { status: 'read'; part: EarlierPart }

function EarlierText({
  sessionId,
  beforeEntryId,
  given,
  target,
}: {
  sessionId: string
  beforeEntryId: string
  given: Earlier
  target: string
}) {
  const [read, setRead] = useState<Read>({ status: 'idle' })
  const load = async () => {
    setRead({ status: 'reading' })
    try {
      const part = await readEarlierPart(sessionId, beforeEntryId)
      setRead(part ? { status: 'read', part } : { status: 'empty' })
    } catch (error) {
      setRead({ status: 'failed', message: errText(error) })
    }
  }
  const shown = read.status === 'read'
  const part = shown ? read.part : null
  const cut = part?.cut
  const otherCut =
    cut !== undefined &&
    (cut.messages !== given.messages ||
      cut.calls !== given.calls ||
      cut.leftOut !== given.leftOut)
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      <Button
        variant="secondary"
        size="sm"
        aria-expanded={shown}
        aria-busy={read.status === 'reading' || undefined}
        disabled={read.status === 'reading'}
        onClick={() => {
          if (shown) setRead({ status: 'idle' })
          else void load()
        }}
      >
        {read.status === 'reading'
          ? 'Reading the text'
          : shown
            ? 'Hide the text'
            : read.status === 'failed'
              ? 'Try again'
              : 'Show the text'}
      </Button>
      {read.status === 'failed' ? (
        <p role="alert" className="wrap-anywhere text-alert">
          The text could not be read: {read.message}
        </p>
      ) : null}
      {read.status === 'empty' ? (
        <p role="status">There is no text to show.</p>
      ) : null}
      {part ? (
        <>
          {otherCut ? (
            <p className="text-pretty">
              Put together again just now, and not the same as what {target} was
              given: {amount(cut)}, {counted(cut.leftOut, 'item')} left out.
            </p>
          ) : null}
          <CardHighlight className="relative w-full min-w-0">
            <section
              aria-label={`The earlier messages as text for ${target}`}
              // biome-ignore lint/a11y/noNoninteractiveTabindex: the scrolling region must be reachable by keyboard
              tabIndex={0}
              className="max-h-80 overflow-auto p-3 pe-10 focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none"
            >
              <pre
                data-handover-text=""
                className="font-mono text-xs leading-5 wrap-anywhere whitespace-pre-wrap text-ink-faint"
              >
                {part.text}
              </pre>
            </section>
            <CopyMessageButton
              text={part.text}
              label="copy the text"
              className="absolute end-1 top-1"
            />
          </CardHighlight>
        </>
      ) : null}
    </div>
  )
}
