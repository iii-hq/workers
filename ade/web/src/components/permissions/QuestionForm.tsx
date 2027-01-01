import {
  type FormEvent,
  type MouseEvent,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { Input } from '@/components/shadcn/input'
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import { ThumbButton } from '@/components/ui/ThumbButton'
import type {
  AskAnswer,
  AskEntry,
  AskOption,
  AskQuestion,
} from '@/lib/backend/ask-entries'
import { cn } from '@/lib/utils'
import { splitQuestion } from './needs-you'

// viewport: phone chrome — how much of the screen the questions take over a
// phone’s keyboard; see viewport-breakpoint-conformance.test.ts.

/** What is chosen for one question. Words of the person's own replace the
 *  option of a single choice, and join those of several. */
interface QuestionChoice {
  picked: readonly string[]
  /** "Something else" is on; its words are in `other`. */
  own: boolean
  other: string
  skipped: boolean
}

/** The radio's value of "Something else". Not a label a question can have:
 *  labels have no control characters. */
const OWN = '\u0000own'

/** The agent's preferred options come picked, so that agreeing is one press.
 *  Never for a card about leave to do something: nothing is agreed to before
 *  the person picks it. */
export function firstChoice(
  question: AskQuestion,
  aboutClass?: string,
): QuestionChoice {
  const recommended =
    aboutClass === 'security'
      ? []
      : question.options.filter((option) => option.recommended)
  return {
    picked: (question.multiSelect ? recommended : recommended.slice(0, 1)).map(
      (option) => option.label,
    ),
    own: question.options.length === 0,
    other: '',
    skipped: false,
  }
}

/** One answer, or `null` while the question still needs one. */
export function answerOf(
  question: AskQuestion,
  choice: QuestionChoice,
): AskAnswer | null {
  const { header } = question
  if (choice.skipped) return { header, skipped: true }
  const other = choice.own && question.freeText ? choice.other.trim() : ''
  // "Something else" with nothing written is not an answer yet.
  if (choice.own && !other) return null
  // The order of the card, whatever the order of the presses.
  const picked = question.options
    .map((option) => option.label)
    .filter((label) => choice.picked.includes(label))
  if (question.multiSelect)
    return picked.length === 0 && !other
      ? null
      : {
          header,
          ...(picked.length > 0 ? { choices: picked } : {}),
          ...(other ? { other } : {}),
        }
  if (other) return { header, other }
  return picked.length > 0 ? { header, choice: picked[0] } : null
}

/** Whether the person may leave the whole card to the agent. Not one about
 *  leave, money or data: those wait for a real answer. */
export function mayLetAgentDecide(entry: AskEntry): boolean {
  return ['scope', 'routine', 'run_health'].includes(
    entry.about?.class ?? 'scope',
  )
}

interface QuestionFormProps {
  entry: AskEntry
  sending: boolean
  armed: boolean
  guard: (run: () => void) => (event: MouseEvent) => void
  onAnswer: (answers: readonly AskAnswer[]) => void
  onLetAgentDecide: () => void
}

/**
 * The agent's questions, answered where the composer was. The questions scroll
 * inside and the two buttons stay in sight, also over a phone's keyboard.
 */
export function QuestionForm({
  entry,
  sending,
  armed,
  guard,
  onAnswer,
  onLetAgentDecide,
}: QuestionFormProps) {
  const { questions, about } = entry
  const [choices, setChoices] = useState<readonly QuestionChoice[]>(() =>
    questions.map((question) => firstChoice(question, about?.class)),
  )
  const sendRef = useRef<HTMLButtonElement>(null)
  const noteId = useId()
  const several = questions.length > 1
  const canLeave = mayLetAgentDecide(entry)
  const canSkip = several || !canLeave
  const given = questions.map((question, i) => answerOf(question, choices[i]))
  const answers = given.filter((answer): answer is AskAnswer => answer !== null)
  const missing = questions.length - answers.length
  const update = (index: number, next: Partial<QuestionChoice>) =>
    setChoices((current) =>
      current.map((choice, i) =>
        i === index ? { ...choice, ...next } : choice,
      ),
    )
  const background = [
    about?.why,
    about?.ticket ? `Card: ${about.ticket}.` : undefined,
    about?.blocks?.length ? `Blocks: ${about.blocks.join(', ')}.` : undefined,
  ].filter(Boolean)

  return (
    <form
      aria-label="Questions from the agent"
      noValidate
      className="flex min-h-0 flex-1 flex-col"
      onSubmit={(event: FormEvent) => {
        event.preventDefault()
        // Enter in a field: the button's own press, with what guards it.
        sendRef.current?.click()
      }}
    >
      {/* Never so high that the buttons leave a screen a keyboard made low. */}
      <div className="-mx-3 flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain px-3 max-sm:max-h-[min(60dvh,calc(100dvh-12rem))] sm:max-h-[min(30rem,50dvh,calc(100dvh-18.5rem))]">
        {background.length > 0 ? (
          <p className="pb-2 text-body text-pretty wrap-anywhere text-ink-faint">
            {background.join(' ')}
          </p>
        ) : null}
        {questions.map((question, index) => (
          <QuestionFields
            // biome-ignore lint/suspicious/noArrayIndexKey: a card's questions never move, and two can share a header.
            key={index}
            question={question}
            place={several ? `${index + 1} of ${questions.length}` : null}
            choice={choices[index]}
            canSkip={canSkip}
            disabled={sending}
            onChange={(next) => update(index, next)}
          />
        ))}
      </div>
      <div className="-mx-3 flex shrink-0 gap-2 border-t border-attention-edge px-3 pt-2.5 sm:justify-end">
        <p id={noteId} role="status" className="sr-only">
          {missing === 0
            ? 'Every question has an answer.'
            : missing === 1
              ? 'One question still needs an answer.'
              : `${missing} questions still need an answer.`}
        </p>
        {canLeave ? (
          <ThumbButton
            variant="secondary"
            aria-disabled={!armed || sending || undefined}
            className={ACTION}
            onClick={guard(onLetAgentDecide)}
          >
            Let the agent decide
          </ThumbButton>
        ) : null}
        <ThumbButton
          ref={sendRef}
          data-question-send=""
          disabled={missing > 0}
          aria-disabled={!armed || sending || undefined}
          aria-describedby={noteId}
          className={ACTION}
          onClick={guard(() => onAnswer(answers))}
        >
          {sending
            ? 'Sending…'
            : several
              ? `Send ${questions.length} answers`
              : 'Send'}
        </ThumbButton>
      </div>
    </form>
  )
}

const ACTION = 'min-w-0 flex-1 sm:flex-none'

function QuestionFields({
  question,
  place,
  choice,
  canSkip,
  disabled,
  onChange,
}: {
  question: AskQuestion
  place: string | null
  choice: QuestionChoice
  canSkip: boolean
  disabled: boolean
  onChange: (next: Partial<QuestionChoice>) => void
}) {
  const titleId = useId()
  const { lead, detail } = splitQuestion(question.question)
  const { multiSelect, options, freeText } = question
  const toggle = (label: string, on: boolean) =>
    onChange({
      picked: on
        ? [...choice.picked, label]
        : choice.picked.filter((picked) => picked !== label),
    })
  return (
    <fieldset
      aria-labelledby={titleId}
      disabled={disabled}
      className="grid min-w-0 gap-x-6 gap-y-1 border-attention-edge py-2.5 not-first:border-t @2xl:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]"
    >
      <div className="flex min-w-0 flex-col">
        <div className="flex min-w-0 items-center gap-2">
          <span className="min-w-0 flex-1 truncate text-body text-ink-faint">
            {[place, question.header].filter(Boolean).join(' · ')}
          </span>
          {canSkip ? (
            <Button
              variant="quiet"
              size="touch"
              className="-my-2.5 -mr-2.5 sm:h-control-sm"
              onClick={() => onChange({ skipped: !choice.skipped })}
            >
              {choice.skipped ? 'Answer instead' : 'Skip'}
            </Button>
          ) : null}
        </div>
        <p
          id={titleId}
          className="text-base font-semibold text-pretty wrap-anywhere"
        >
          {lead}
        </p>
        {detail ? <Folded text={detail} /> : null}
        {multiSelect && !choice.skipped ? (
          <p className="text-body text-ink-faint">Choose any that apply.</p>
        ) : null}
      </div>
      {choice.skipped ? (
        <p className="text-sm text-ink-faint">
          Skipped: the agent decides this one.
        </p>
      ) : options.length === 0 ? (
        <OwnWords
          labelledBy={titleId}
          value={choice.other}
          onChange={(other) => onChange({ other })}
        />
      ) : multiSelect ? (
        <div className="flex min-w-0 flex-col">
          {options.map((option) => (
            <Row key={option.label} option={option}>
              <Checkbox
                className="mt-0.5 size-5"
                checked={choice.picked.includes(option.label)}
                onCheckedChange={(on) => toggle(option.label, on === true)}
              />
            </Row>
          ))}
          {freeText ? (
            <Row option={{ label: 'Something else' }}>
              <Checkbox
                className="mt-0.5 size-5"
                checked={choice.own}
                onCheckedChange={(on) => onChange({ own: on === true })}
              />
            </Row>
          ) : null}
          {freeText && choice.own ? (
            <OwnWords
              autoFocus
              labelledBy={titleId}
              value={choice.other}
              onChange={(other) => onChange({ other })}
            />
          ) : null}
        </div>
      ) : (
        <div className="flex min-w-0 flex-col">
          <RadioGroup
            aria-labelledby={titleId}
            value={choice.own ? OWN : (choice.picked[0] ?? '')}
            onValueChange={(value) =>
              onChange(
                value === OWN
                  ? { own: true }
                  : { own: false, picked: [String(value)] },
              )
            }
          >
            <div className="flex min-w-0 flex-col">
              {options.map((option) => (
                <Row key={option.label} option={option}>
                  <RadioGroupItem
                    value={option.label}
                    className="mt-0.5 size-5"
                  />
                </Row>
              ))}
              {freeText ? (
                <Row
                  option={{
                    label: 'Something else',
                    ...(choice.own
                      ? {}
                      : { description: 'Write your own answer' }),
                  }}
                >
                  <RadioGroupItem value={OWN} className="mt-0.5 size-5" />
                </Row>
              ) : null}
            </div>
          </RadioGroup>
          {freeText && choice.own ? (
            <OwnWords
              autoFocus
              labelledBy={titleId}
              value={choice.other}
              onChange={(other) => onChange({ other })}
            />
          ) : null}
        </div>
      )}
    </fieldset>
  )
}

/** An option: the whole row is the target. */
function Row({
  option,
  children,
}: {
  option: AskOption
  children: React.ReactNode
}) {
  const { label, description, recommended } = option
  const folds = !!description && isLong(description)
  return (
    <div className="flex min-w-0 flex-col">
      {/* biome-ignore lint/a11y/noLabelWithoutControl: the control is the child. */}
      <label className="flex min-h-11 min-w-0 cursor-pointer items-start gap-3 py-2 @2xl:min-h-9 @2xl:py-1.5">
        {children}
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="text-sm font-medium wrap-anywhere text-ink">
            {label}
            {recommended ? (
              <span className="ml-2 inline-block rounded-sm border border-edge px-1.5 text-xs font-normal text-ink-faint">
                Recommended
              </span>
            ) : null}
          </span>
          {description && !folds ? (
            <span className="text-body text-pretty wrap-anywhere whitespace-pre-line text-ink-faint">
              {description}
            </span>
          ) : null}
        </span>
      </label>
      {/* Its own button opens it, so it stands beside the label. */}
      {description && folds ? (
        <div className="-mt-2 pb-2 pl-8">
          <Folded text={description} />
        </div>
      ) : null}
    </div>
  )
}

/** Longer than this it folds to four lines behind "Show more". */
const FOLD_CHARS = 180
const isLong = (text: string) =>
  text.length > FOLD_CHARS || text.split('\n').length > 4

function Folded({ text }: { text: string }) {
  const [open, setOpen] = useState(false)
  const folds = isLong(text)
  return (
    <>
      <p
        className={cn(
          'text-body text-pretty wrap-anywhere whitespace-pre-line text-ink-faint',
          folds && !open && 'line-clamp-4',
        )}
      >
        {text}
      </p>
      {folds ? (
        <Button
          variant="quiet"
          size="sm"
          className="-ml-2.5 self-start"
          aria-expanded={open}
          onClick={() => setOpen((value) => !value)}
        >
          {open ? 'Show less' : 'Show more'}
        </Button>
      ) : null}
    </>
  )
}

/** The person's own answer. In sight when the keyboard comes up. */
function OwnWords({
  labelledBy,
  value,
  onChange,
  autoFocus,
}: {
  labelledBy: string
  value: string
  onChange: (text: string) => void
  autoFocus?: boolean
}) {
  const ref = useRef<HTMLInputElement>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, as it opens.
  useLayoutEffect(() => {
    if (autoFocus) ref.current?.focus({ preventScroll: true })
  }, [])
  return (
    <div className="my-1 rounded-field bg-background">
      <Input
        ref={ref}
        aria-labelledby={labelledBy}
        aria-description="Your own answer"
        value={value}
        placeholder="Write your own answer"
        enterKeyHint="send"
        className="h-11.5"
        onFocus={(event) =>
          event.currentTarget.scrollIntoView?.({ block: 'nearest' })
        }
        onChange={(event) => onChange(event.target.value)}
      />
    </div>
  )
}
