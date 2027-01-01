import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  CircleAlert,
  Hand,
  Square,
} from '@iii-workers/icons'
import {
  type FormEvent,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { flushSync } from 'react-dom'
import { Button } from '@/components/shadcn/button'
import { Textarea } from '@/components/shadcn/textarea'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { ThumbButton } from '@/components/ui/ThumbButton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { cn } from '@/lib/utils'
import { AlwaysPopover } from './AlwaysPopover'
import { AskRequestBody } from './AskRequest'
import {
  type AskNeed,
  alwaysLead,
  alwaysOptions,
  denialOf,
  type Need,
  needMarks,
  needShape,
  needWords,
} from './needs-you'
import { QuestionForm } from './QuestionForm'
import { RequestTile } from './RequestCard'
import { useArmed } from './use-armed'
import { type NeedsYou, useNeedsYouContext } from './use-needs-you'

// viewport: phone chrome — on a phone the bar takes the composer's whole place,
// edge to edge; in a pane it is a card. See
// viewport-breakpoint-conformance.test.ts.

interface NeedsYouBarProps {
  /** Who works here, as the person knows it: "Claude Code". */
  harness: string
  /** Stops the turn that waits. Absent when none runs. */
  onStop?: () => void
  /** Which way a request's card is, when it is scrolled out of view. */
  awayOf?: (messageId: string) => 'up' | 'down' | null
  /** Scrolls the transcript to a request's card. */
  onShow?: (messageId: string) => void
  /** Clears a question nobody needs answered any more, telling the agent
   *  nothing. */
  onDismiss?: (need: AskNeed) => void
  /** The composer this bar stands in for. Absent in a chat without one. */
  composer?: {
    /** The person is writing in it right now: a request that arrives meanwhile
     *  does not take its place. */
    isWriting: () => boolean
    focus: () => void
    /** Takes words typed for a request that went away before they were sent. */
    insert: (text: string) => void
  }
}

/**
 * The composer's place while something waits on the person: the one place
 * where a request is answered. It stands before the composer's own element,
 * which it hides while it is open.
 *
 * It shows one request at a time. It is folded to a row while the request's
 * card is scrolled away (to read what led to it), while the person was writing
 * as it came, or when they fold it to write instead.
 */
export function NeedsYouBar(props: NeedsYouBarProps) {
  const needsYou = useNeedsYouContext()
  const active = needsYou?.active ?? null
  const shown = !!active && !!needsYou?.canAnswer(active)
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const wasShownRef = useRef(false)
  const heldFocusRef = useRef(false)
  const goOnRef = useRef<(() => void) | undefined>(undefined)
  // A phone would open its keyboard over what the agent does next.
  goOnRef.current = phone ? undefined : props.composer?.focus
  // The bar leaves with the button that was pressed; whoever works with a
  // keyboard goes on in the composer.
  useLayoutEffect(() => {
    if (wasShownRef.current && !shown && heldFocusRef.current)
      goOnRef.current?.()
    wasShownRef.current = shown
    if (!shown) heldFocusRef.current = false
  }, [shown])
  if (!needsYou || !active || !shown) return null
  return (
    <section
      aria-label="Needs you"
      data-needs-you-bar=""
      className="min-w-0 has-data-hides-composer:[&+*]:hidden"
      onFocusCapture={() => {
        heldFocusRef.current = true
      }}
      onBlurCapture={(event) => {
        // To nowhere: the pressed button was taken away under the focus.
        if (event.relatedTarget) heldFocusRef.current = false
      }}
    >
      <Bar {...props} needsYou={needsYou} need={active} />
    </section>
  )
}

const SURFACE =
  'flex min-h-0 min-w-0 flex-col border-attention-edge bg-attention-surface font-inter text-ink max-sm:-mx-3 max-sm:-mb-3 max-sm:border-t sm:rounded-2xl sm:border'

function Bar({
  needsYou,
  need,
  harness,
  onStop,
  awayOf,
  onShow,
  onDismiss,
  composer,
}: NeedsYouBarProps & { needsYou: NeedsYou; need: Need }) {
  const { needs, index, select } = needsYou
  const words = needWords(need)
  const shape = needShape(need)
  const status = needsYou.statusOf(need.key)
  const sending = !!status && status.error === undefined
  const failed = status?.error !== undefined ? status : null
  const away = need.messageId ? (awayOf?.(need.messageId) ?? null) : null

  // Folded by the person, or because they were writing when it came.
  const [folded, setFolded] = useState(() => composer?.isWriting() ?? false)
  // Scrolled away from: folded until the card is back, or they ask for it.
  const [reading, setReading] = useState(away !== null)
  const [denying, setDenying] = useState(false)
  const [reason, setReason] = useState('')
  const open = !folded && !reading
  const regionRef = useRef<HTMLDivElement>(null)
  const fieldRef = useRef<HTMLTextAreaElement>(null)
  // The same place with other buttons in it is a new thing to read, too.
  const { armed, guard, press } = useArmed(
    open ? `${need.key} ${denying ? 'deny' : ''}` : null,
  )

  // A request the person went to stays open while its card is on its way in.
  const goingToRef = useRef<string | null>(null)
  useEffect(() => {
    if (away === null) {
      goingToRef.current = null
      setReading(false)
      return
    }
    if (goingToRef.current === need.key) return
    // Not from under the words being typed: the keyboard leaves the list too
    // little room to show anything.
    if (regionRef.current?.contains(document.activeElement)) return
    setReading(true)
  }, [away, need.key])
  const show = (target: Need) => {
    goingToRef.current = target.key
    setReading(false)
    if (target.messageId) onShow?.(target.messageId)
  }

  // What was typed and not sent; a denial takes its words with it.
  const unsentRef = useRef('')
  unsentRef.current = reason.trim()
  const sentRef = useRef(false)
  if (failed) sentRef.current = false
  const composerRef = useRef(composer)
  composerRef.current = composer
  const keyRef = useRef(need.key)
  // Another request takes the place: nothing typed or opened for the one
  // before it carries over, and the focus leaves the button it was on.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the key is the change; the rest is read at that moment.
  useLayoutEffect(() => {
    if (keyRef.current === need.key) return
    keyRef.current = need.key
    const unsent = reason.trim()
    setReason('')
    setDenying(false)
    setFolded(composer?.isWriting() ?? false)
    if (unsent && !sentRef.current) composer?.insert(unsent)
    sentRef.current = false
    if (open && away !== null) show(need)
    const region = regionRef.current
    if (region?.contains(document.activeElement))
      region.focus({ preventScroll: true })
  }, [need.key])
  // Gone altogether, with words in the field.
  useEffect(
    () => () => {
      if (unsentRef.current && !sentRef.current)
        composerRef.current?.insert(unsentRef.current)
    },
    [],
  )

  const count = needs.length
  const several = count > 1
  const place = `${index + 1} of ${count}`
  const go = (step: 1 | -1) => {
    const target = needs[(index + step + count) % count]
    goingToRef.current = target.key
    select(target.key)
    if (target.messageId && awayOf?.(target.messageId))
      onShow?.(target.messageId)
  }
  const who = needsYou.whoAsks(need)
  const always = alwaysOptions(need, who)
  const decides = shape === 'permission' || shape === 'folder'
  const canSay = decides && needsYou.canSayWhy(need)
  const answer = needsYou.answer
  const retries = (action: string) => failed?.action === action
  const beginDenying = () => {
    // In the press itself: a phone opens its keyboard only then.
    flushSync(() => setDenying(true))
    fieldRef.current?.focus()
  }
  const writeInstead = () => {
    flushSync(() => setFolded(true))
    composer?.focus()
  }

  return (
    <>
      {open ? null : (
        <div
          data-needs-you="folded"
          // Reading needs the room; writing needs the composer.
          data-hides-composer={folded ? undefined : ''}
          className={cn(
            SURFACE,
            'px-3 py-1.5',
            folded && 'max-sm:mb-2 sm:mb-2',
          )}
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <span
              aria-hidden="true"
              className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-attention-tile text-attention"
            >
              <Hand className="size-5" />
            </span>
            <span className="flex min-w-0 flex-1 flex-col">
              <span className="truncate text-sm font-semibold">
                {words.title}
              </span>
              <span className="truncate text-body font-medium text-attention">
                Needs you{count > 1 ? ` · ${place}` : ''}
              </span>
            </span>
            <Button
              size="touch"
              className="sm:h-control-lg"
              data-needs-you-show=""
              onClick={() => {
                setFolded(false)
                show(need)
              }}
            >
              {away === 'down' ? (
                <ArrowDown aria-hidden="true" />
              ) : away === 'up' ? (
                <ArrowUp aria-hidden="true" />
              ) : null}
              Show
            </Button>
          </div>
        </div>
      )}
      {/* Kept while folded: a question half answered is still half answered. */}
      <div
        ref={regionRef}
        tabIndex={-1}
        data-needs-you={open ? 'open' : 'hidden'}
        data-hides-composer={open ? '' : undefined}
        data-request-key={need.key}
        aria-busy={sending || undefined}
        className={cn(
          SURFACE,
          'px-3 pt-1 pb-3 outline-none sm:p-3 sm:pt-2',
          !open && 'hidden',
        )}
        {...press}
      >
        <div
          className={cn(
            'flex min-w-0 shrink-0 flex-col',
            shape !== 'questions' &&
              !denying &&
              !several &&
              '@2xl:flex-row @2xl:items-center @2xl:gap-2',
          )}
        >
          <div className="flex min-h-10 min-w-0 flex-1 items-center gap-1">
            <span className="flex min-w-0 flex-1 items-center gap-2 text-base">
              <Hand
                aria-hidden="true"
                className="size-4 shrink-0 text-attention"
              />
              {denying ? (
                <span className="min-w-0 truncate font-semibold text-attention">
                  Deny {words.object}
                </span>
              ) : (
                <>
                  <span className="shrink-0 font-semibold text-attention">
                    Needs you
                  </span>
                  {/* The card right above says it on a phone; a question is
                      asked in full right under this line. */}
                  {shape === 'questions' || several ? null : (
                    <span className="hidden min-w-0 truncate text-sm @2xl:inline">
                      {words.title}
                      {who ? (
                        <span className="text-ink-faint">
                          {' '}
                          · Sub-agent · {who}
                        </span>
                      ) : null}
                    </span>
                  )}
                </>
              )}
            </span>
            {denying ? (
              <Button
                variant="ghost"
                size="touch"
                disabled={sending}
                onClick={() => {
                  setDenying(false)
                  setReason('')
                }}
              >
                Cancel
              </Button>
            ) : (
              <>
                {several ? (
                  <span className="flex shrink-0 items-center">
                    <IconButton
                      size="touch"
                      label="Previous request"
                      onClick={() => go(-1)}
                    >
                      <ChevronLeft aria-hidden="true" className="size-4.5" />
                    </IconButton>
                    <span className="text-sm text-ink tabular-nums">
                      {place}
                    </span>
                    <IconButton
                      size="touch"
                      label="Next request"
                      onClick={() => go(1)}
                    >
                      <ChevronRight aria-hidden="true" className="size-4.5" />
                    </IconButton>
                  </span>
                ) : null}
                {onDismiss && shape === 'questions' && need.kind === 'ask' ? (
                  <Button
                    variant="quiet"
                    size="touch"
                    disabled={sending}
                    data-question-dismiss={need.messageId ?? need.key}
                    title="Dismiss without telling the agent"
                    onClick={guard(() => onDismiss(need))}
                  >
                    Dismiss
                  </Button>
                ) : null}
                {onStop ? (
                  <Button variant="quiet" size="touch" onClick={onStop}>
                    <Square aria-hidden="true" />
                    Stop
                  </Button>
                ) : null}
                {composer ? (
                  <IconButton
                    size="touch"
                    label="Write a message instead"
                    onClick={writeInstead}
                  >
                    <ChevronDown aria-hidden="true" className="size-4.5" />
                  </IconButton>
                ) : null}
              </>
            )}
          </div>

          {denying || shape === 'questions' ? null : (
            <div
              className={cn(
                'flex min-w-0 flex-col',
                several && '@2xl:flex-row @2xl:items-center @2xl:gap-3',
              )}
            >
              {several || !need.messageId || shape === 'message' ? (
                <div
                  className={cn(
                    'flex min-h-9 min-w-0 flex-1 items-center gap-2.5 py-1',
                    !several && '@2xl:hidden',
                  )}
                >
                  <RequestTile glyph={words.glyph} size="sm" />
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="truncate text-sm font-semibold">
                      {words.title}
                    </span>
                    {who || shape === 'message' ? (
                      <span className="truncate text-body text-ink-faint">
                        {who
                          ? `Sub-agent · ${who}`
                          : 'If you decline, the sender is told.'}
                      </span>
                    ) : null}
                  </span>
                </div>
              ) : null}
              <div
                // What the commands "Approve" and "Deny" press.
                data-approval-actions={decides ? '' : undefined}
                className="flex shrink-0 gap-2 py-1 @2xl:py-0"
              >
                <ThumbButton
                  variant="secondary"
                  data-message-action="deny"
                  aria-disabled={!armed || sending || undefined}
                  className={ACTION}
                  onClick={guard(() => void answer(need, { kind: 'deny' }))}
                >
                  {shape === 'message'
                    ? 'Decline'
                    : retries('Deny')
                      ? 'Try again'
                      : 'Deny'}
                </ThumbButton>
                {decides && always.length > 0 ? (
                  <AlwaysPopover
                    requestKey={need.key}
                    lead={alwaysLead(need, harness)}
                    options={always}
                    marks={needMarks(need)}
                    trigger="Always…"
                    disabled={sending}
                    className={ACTION}
                    onConfirm={(value) =>
                      void answer(need, { kind: 'always', value })
                    }
                  />
                ) : null}
                <ThumbButton
                  data-message-action="approve"
                  aria-disabled={!armed || sending || undefined}
                  className={ACTION}
                  onClick={guard(
                    () => void answer(need, { kind: 'allow-once' }),
                  )}
                >
                  {sending
                    ? 'Sending…'
                    : retries('Allow once')
                      ? 'Try again'
                      : shape === 'message'
                        ? 'Deliver'
                        : 'Allow once'}
                </ThumbButton>
              </div>
            </div>
          )}
        </div>

        {failed ? (
          <p
            role="alert"
            className="flex min-w-0 shrink-0 gap-2 py-1.5 text-sm wrap-anywhere"
          >
            <CircleAlert
              aria-hidden="true"
              className="mt-0.5 size-4 shrink-0 text-alert"
            />
            <span className="min-w-0">
              Could not send “{failed.action}”. {failed.error}
            </span>
          </p>
        ) : null}

        {/* What the card says, where there is no card to say it. */}
        {need.kind === 'ask' && !need.messageId && !denying ? (
          <div className="-mx-3 flex max-h-60 flex-col gap-2.5 overflow-y-auto py-1 empty:hidden">
            <AskRequestBody need={need} />
          </div>
        ) : null}
        {decides && always.length === 0 && !denying ? (
          <p className="py-1 text-sm text-ink-faint">
            {shape === 'folder'
              ? 'This folder is asked for every time.'
              : 'This tool asks every time.'}
          </p>
        ) : null}

        {shape === 'questions' && need.kind === 'ask' ? (
          <QuestionForm
            key={need.key}
            entry={need.entry}
            sending={sending}
            armed={armed}
            guard={guard}
            onAnswer={(answers) =>
              void answer(need, { kind: 'answers', answers })
            }
            onLetAgentDecide={() =>
              void answer(need, { kind: 'let-agent-decide' })
            }
          />
        ) : null}

        {shape === 'message' && always.length > 0 ? (
          <AlwaysPopover
            requestKey={need.key}
            lead={alwaysLead(need, harness)}
            options={always}
            marks={[]}
            title="Always deliver"
            trigger="Always deliver…"
            disabled={sending}
            className="mt-1 w-full"
            onConfirm={(value) => void answer(need, { kind: 'always', value })}
          />
        ) : null}

        {canSay && denying ? (
          <DenyReason
            need={need}
            reason={reason}
            onReason={setReason}
            fieldRef={fieldRef}
            sending={sending}
            armed={armed}
            onSend={guard(() => {
              const text = reason.trim()
              if (!text) return
              sentRef.current = true
              void answer(need, { kind: 'deny', reason: text })
            })}
          />
        ) : canSay ? (
          <Pressable
            data-deny-instead=""
            disabled={sending}
            onClick={beginDenying}
            className="mt-1 flex h-11.5 w-full shrink-0 items-center rounded-full border border-edge bg-background px-4 text-left text-base text-ink-faint hover:border-input sm:mt-2 sm:h-control-touch sm:rounded-xl sm:text-sm"
          >
            Tell the agent what to do instead…
          </Pressable>
        ) : null}
      </div>
    </>
  )
}

const ACTION = 'min-w-0 flex-1 @2xl:flex-none'

/** "No, and do this instead": denies with the person's words. */
function DenyReason({
  need,
  reason,
  onReason,
  fieldRef,
  sending,
  armed,
  onSend,
}: {
  need: Need
  reason: string
  onReason: (text: string) => void
  fieldRef: React.RefObject<HTMLTextAreaElement | null>
  sending: boolean
  armed: boolean
  onSend: (event: React.MouseEvent) => void
}) {
  const id = useId()
  const buttonRef = useRef<HTMLButtonElement>(null)
  const follows = denialOf(need, reason).with === 'message'
  return (
    <form
      className="flex min-h-0 flex-col gap-1.5 overflow-y-auto pt-1"
      onSubmit={(event: FormEvent) => event.preventDefault()}
    >
      <label htmlFor={id} className="text-sm">
        Tell the agent what to do instead
      </label>
      <div className="shrink-0 rounded-field bg-background">
        <Textarea
          id={id}
          ref={fieldRef}
          rows={3}
          value={reason}
          disabled={sending}
          aria-describedby={`${id}-note`}
          className="max-h-40 min-h-22"
          onChange={(event) => onReason(event.target.value)}
          onKeyDown={(event) => {
            if (
              event.key === 'Enter' &&
              (event.metaKey || event.ctrlKey) &&
              !event.nativeEvent.isComposing
            ) {
              event.preventDefault()
              buttonRef.current?.click()
            }
          }}
        />
      </div>
      <p id={`${id}-note`} className="text-body text-ink-faint">
        {follows
          ? 'This is denied, and your words follow as your next message.'
          : 'The agent skips this and reads your reason.'}
      </p>
      <ThumbButton
        ref={buttonRef}
        data-message-action="deny-with-reason"
        disabled={!reason.trim()}
        aria-disabled={!armed || sending || undefined}
        className="shrink-0 sm:self-end"
        onClick={onSend}
      >
        {sending ? 'Sending…' : 'Deny and send'}
      </ThumbButton>
    </form>
  )
}
