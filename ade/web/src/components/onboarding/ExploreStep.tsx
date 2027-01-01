import {
  ArrowRight,
  BookOpen,
  Bot,
  Compass,
  Hammer,
  Info,
  Link2,
  LoaderCircle,
  type LucideIcon,
  MessageSquareText,
  Receipt,
  Route,
} from '@iii-workers/icons'
import { m, useReducedMotion } from 'motion/react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { DEFAULT_AGENT_ID } from '@/components/chat/agent-defaults'
import { Pressable } from '@/components/ui/Pressable'
import { Skeleton } from '@/components/ui/Skeleton'
import type { KitInstall } from '@/lib/onboarding/kits'
import type { ExamplePrompt } from '@/lib/onboarding/prompts'
import { cn } from '@/lib/utils'
import { Button } from './controls'
import { FooterHint, StepHeader, StepLayout } from './parts'

/** The learn-iii tour, as Explore iii starts it. */
export type TourState =
  | { kind: 'idle' }
  /**
   * Getting the tour ready: adding its worker, waiting for its command.
   * `adding` names the registry worker being added (none when it is only
   * waiting for the tour to load), `note` the install's latest progress.
   */
  | { kind: 'preparing'; adding?: string; note?: string }
  | { kind: 'failed'; error: string }

/**
 * The icon an example prompt leads with: what its title says it builds —
 * a link, an expense list, an agent, an explanation — read from the words
 * the title uses, since the prompts come from the project's own file. A
 * title that names none of these falls back to what its agent does: the
 * worker builder builds, the default profile reads and explains.
 */
const PROMPT_ICONS: readonly [RegExp, LucideIcon][] = [
  [/\b(link|url|redirect)/i, Link2],
  [/\b(expense|invoice|receipt|budget|cost)/i, Receipt],
  [/\bagent/i, Bot],
  [/\b(explain|overview|understand|tour)/i, BookOpen],
  [/\b(build|create|make)\b/i, Hammer],
]

function promptIcon(
  prompt: Pick<ExamplePrompt, 'title' | 'agent'>,
): LucideIcon {
  const match = PROMPT_ICONS.find(([words]) => words.test(prompt.title))
  if (match) return match[1]
  if (prompt.agent === DEFAULT_AGENT_ID) return BookOpen
  if (prompt.agent.includes('builder')) return Hammer
  return MessageSquareText
}

/*
 * Both screens here are a choice, made in two moves: pick one of the
 * options, then confirm it with the footer's button, which names what it
 * will do. Explore on my own starts out picked, so the button closes setup
 * into a chat until another option is picked. The options are one card of
 * rows and a single-choice group: arrow keys move the pick, Space or a click
 * sets it, and the picked row's radio is filled.
 */

const PICK_CLASS =
  'group flex w-full min-w-0 items-start gap-3 px-4 py-3.5 text-left transition-colors hover:bg-surface-hover duration-150 ease-[var(--motion-ease-standard)] focus-visible:ring-inset disabled:pointer-events-none disabled:opacity-70 motion-reduce:transition-none'
/** The card the rows sit in, a hairline between each. */
const PICK_LIST = 'setup-rows outline-none'

/** Rows rise in one after another as the screen opens; nothing waits on it. */
const ROW_ENTER = { duration: 0.2, ease: [0.23, 1, 0.32, 1] as const }
const ROW_STAGGER_S = 0.03

/** The mark at a row's end: a radio, filled when the row is picked. */
function Mark({ checked }: { checked: boolean }) {
  return (
    <span
      aria-hidden
      data-pick-mark="radio"
      className={cn(
        'size-5 shrink-0 rounded-full transition-[border-width,border-color] duration-150 ease-[var(--motion-ease-standard)] motion-reduce:transition-none',
        checked
          ? 'border-6 border-primary'
          : 'border-2 border-input group-hover:border-ring',
      )}
    />
  )
}

/** One option of a group: the whole row is the radio. */
function Pick({
  checked,
  tabbable,
  disabled,
  onPick,
  buttonRef,
  lead,
  title,
  body,
  note,
  order,
}: {
  checked: boolean
  /** The one row the Tab key lands on: the picked one, else the first. */
  tabbable: boolean
  disabled?: boolean
  onPick: () => void
  buttonRef: (element: HTMLButtonElement | null) => void
  /** What starts the row: an icon, a number. */
  lead: React.ReactNode
  title: string
  body?: string
  /** Why the row can't be picked right now, said under it. */
  note?: string
  /** Its place in the list, for the entrance stagger. */
  order: number
}) {
  const reduceMotion = useReducedMotion()
  return (
    <m.div
      initial={reduceMotion ? false : { opacity: 0, y: 4 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ ...ROW_ENTER, delay: order * ROW_STAGGER_S }}
    >
      <Pressable
        ref={buttonRef}
        role="radio"
        aria-checked={checked}
        tabIndex={tabbable ? 0 : -1}
        disabled={disabled}
        onClick={onPick}
        className={PICK_CLASS}
      >
        {lead}
        <span className="flex min-w-0 flex-1 flex-col gap-px">
          <span className="text-base font-medium leading-5.5 text-ink">
            {title}
          </span>
          {body ? (
            <span className="text-pretty text-sm leading-5 text-muted-foreground">
              {body}
            </span>
          ) : null}
          {disabled && note ? (
            <span className="mt-1 flex items-center gap-1.5 text-pretty text-sm leading-5 text-ink">
              <Info className="size-4 shrink-0" aria-hidden />
              {note}
            </span>
          ) : null}
        </span>
        <Mark checked={checked} />
      </Pressable>
    </m.div>
  )
}

/**
 * The keyboard half of a radio group: arrow keys move the pick across the
 * enabled rows and put the focus with it. Rows register themselves by key.
 * On arrival with nothing picked, the group itself takes the focus: no row
 * looks picked until one is, and the first arrow key picks the first row.
 */
function usePickGroup<K extends string>(
  keys: readonly K[],
  enabled: (key: K) => boolean,
  picked: K | null,
  onPick: (key: K) => void,
  /** The rows are on screen; when they come back, they arrive again. */
  active = true,
  /**
   * Whether arriving moves the focus into the rows. Off while the pick is a
   * default, so setup's primary button keeps the focus and Enter takes it.
   */
  claimFocus = true,
) {
  const buttons = useRef(new Map<K, HTMLButtonElement>())
  const register = useCallback(
    (key: K) => (element: HTMLButtonElement | null) => {
      if (element) buttons.current.set(key, element)
      else buttons.current.delete(key)
    },
    [],
  )
  const onKeyDown = (event: React.KeyboardEvent) => {
    const step =
      event.key === 'ArrowDown' || event.key === 'ArrowRight'
        ? 1
        : event.key === 'ArrowUp' || event.key === 'ArrowLeft'
          ? -1
          : 0
    if (step === 0) return
    const open = keys.filter(enabled)
    if (open.length === 0) return
    // From the row that has the focus. On arrival with nothing picked the
    // group has it, and the first key picks the first row.
    const focused = open.find(
      (key) => buttons.current.get(key) === document.activeElement,
    )
    const at = open.indexOf(focused ?? picked ?? open[0])
    const next =
      focused === undefined && picked === null
        ? open[0]
        : open[(at + step + open.length) % open.length]
    event.preventDefault()
    onPick(next)
    buttons.current.get(next)?.focus()
  }
  const first = keys.find(enabled) ?? null
  const tabbable = (key: K) => (picked ? key === picked : key === first)
  // On arrival, two frames on — after setup's own focus move, which runs on
  // the first — the picked row takes the focus, else the group. The first
  // row can open later (the examples are read after the screen shows):
  // then it takes the focus only if the focus is already on a row, so a
  // reader who has moved on is not pulled back.
  const arrived = useRef(false)
  useEffect(() => {
    if (!active) {
      arrived.current = false
      return
    }
    if (!arrived.current && !claimFocus) {
      arrived.current = true
      return
    }
    // On arrival the picked row, else the group (found from the first
    // row); after that only the first row, when it opens late and the
    // focus is still on a row.
    const key = arrived.current
      ? picked === null
        ? first
        : null
      : (picked ?? first)
    if (key === null) {
      // No row to arrive on: rows that open later are late, not arrival.
      arrived.current = true
      return
    }
    const target = buttons.current.get(key)
    if (!target) return
    const take = () => {
      const within = [...buttons.current.values()].some(
        (button) => button === document.activeElement,
      )
      if (!arrived.current && picked === null) {
        target.closest<HTMLElement>('[role="radiogroup"]')?.focus()
      } else if (!arrived.current || within) {
        target.focus()
      }
      arrived.current = true
    }
    let inner = 0
    const outer = requestAnimationFrame(() => {
      inner = requestAnimationFrame(take)
    })
    return () => {
      cancelAnimationFrame(outer)
      cancelAnimationFrame(inner)
    }
  }, [picked, first, active, claimFocus])
  return { register, onKeyDown, tabbable }
}

function Lead({
  icon: Icon,
  spinning,
}: {
  icon: LucideIcon
  spinning?: boolean
}) {
  return (
    <Icon
      className={cn(
        'size-5 shrink-0 text-ink-faint',
        spinning && 'animate-spin motion-reduce:animate-none',
      )}
      aria-hidden
    />
  )
}

/**
 * The project's example prompts, one row each, led by an icon for what
 * its agent does. Picking one and confirming starts a chat that sends it.
 */
export function ExampleList({
  prompts,
  picked,
  onPick,
}: {
  prompts: readonly ExamplePrompt[] | null
  /** The index of the picked prompt. */
  picked: number | null
  onPick: (index: number) => void
}) {
  const keys = (prompts ?? []).map((_, index) => String(index))
  const group = usePickGroup(
    keys,
    () => true,
    picked === null ? null : String(picked),
    (key) => onPick(Number(key)),
  )
  return (
    <>
      <StepHeader
        title="Build an example project"
        lead="Pick one, and a new chat starts building it."
      />
      {prompts === null ? (
        <div
          role="status"
          aria-label="Loading example prompts"
          className="flex flex-col gap-2.5"
        >
          {[0, 1, 2, 3].map((key) => (
            <Skeleton key={key} className="h-18.5 rounded-lg" />
          ))}
        </div>
      ) : (
        <div
          role="radiogroup"
          aria-label="Example projects"
          tabIndex={-1}
          className={PICK_LIST}
          onKeyDown={group.onKeyDown}
        >
          {prompts.map((prompt, index) => {
            const key = String(index)
            return (
              <Pick
                // biome-ignore lint/suspicious/noArrayIndexKey: the list is read whole; two prompts may share a title
                key={index}
                order={index}
                checked={picked === index}
                tabbable={group.tabbable(key)}
                onPick={() => onPick(index)}
                buttonRef={group.register(key)}
                lead={<Lead icon={promptIcon(prompt)} />}
                title={prompt.title}
                body={prompt.description}
              />
            )
          })}
        </div>
      )}
    </>
  )
}

type ChoiceId = 'example' | 'tour' | 'own'
const CHOICES: readonly ChoiceId[] = ['example', 'tour', 'own']

/**
 * The step after Ready: build an example (the project's example prompts,
 * one more page in), take the learn-iii tour, or close setup and explore.
 * The first two need a model to answer them. One is picked, then the
 * footer's button — Choose a project, Start the tour, Explore on my own — does it;
 * with nothing picked the button is Close setup, and closes setup.
 */
export function ExploreStep({
  connected,
  prompts,
  onPrompt,
  tour,
  onTour,
  onOwn,
  onFinish,
  onBack,
  failedKits = [],
  onRetryKit = () => undefined,
}: {
  /** A model is connected: the examples and the tour can run. */
  connected: boolean
  /** The project's example prompts; `null` while they are being read. */
  prompts: readonly ExamplePrompt[] | null
  /** Close the wizard and open a new chat that sends this prompt. */
  onPrompt: (prompt: ExamplePrompt) => void
  tour: TourState
  /** Get the tour ready, close the wizard and show it. */
  onTour: () => void
  /** Close the wizard and hand the composer the focus: Explore on my own. */
  onOwn: () => void
  /** Close the wizard: Close setup, with nothing picked. */
  onFinish: () => void
  /** Back to the last setup step. */
  onBack: () => void
  /**
   * Template kits whose install failed before the Directory saved a plan:
   * nothing else shows them (a planned kit waits in Agents & Skills → Kits), so
   * the last step says so and offers to retry. Kits also install again on
   * the next page load.
   */
  failedKits?: readonly KitInstall[]
  onRetryKit?: (kit: string) => void
}) {
  const [examples, setExamples] = useState(false)
  const [picked, setPicked] = useState<ChoiceId | null>(null)
  const [prompt, setPrompt] = useState<number | null>(null)
  // The pick is an index into the list it was made from; a new list (the
  // project's file re-read) may order its prompts differently.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `prompts` changing is the point
  useEffect(() => setPrompt(null), [prompts])
  const preparing = tour.kind === 'preparing'
  const count = prompts?.length ?? 0
  const available: Record<ChoiceId, boolean> = {
    example: connected && count > 0,
    tour: connected,
    own: true,
  }
  // A pick that has since gone out of reach (the model left, the examples
  // emptied) counts as no pick: the button goes back to Close setup. While
  // the tour gets ready its row stays ticked and every row holds still.
  // Until something is picked, exploring alone is: the primary button gets
  // the focus, so Enter from the last setup step closes setup into a chat.
  const wanted = picked ?? 'own'
  const choice = available[wanted] ? wanted : null
  const can = (id: ChoiceId) => available[id] && !preparing
  const group = usePickGroup(
    CHOICES,
    can,
    choice,
    setPicked,
    !examples,
    picked !== null || choice === null,
  )

  if (examples) {
    const chosen = prompt !== null ? prompts?.[prompt] : undefined
    return (
      <StepLayout
        centered
        onBack={() => setExamples(false)}
        footer={
          <span className="flex min-w-0 items-center gap-3">
            {chosen || prompts?.length === 0 ? null : (
              <FooterHint>Pick a project above to start</FooterHint>
            )}
            <Button
              disabled={!chosen}
              onClick={() => chosen && onPrompt(chosen)}
            >
              Start building
              <ArrowRight aria-hidden />
            </Button>
          </span>
        }
      >
        <ExampleList prompts={prompts} picked={prompt} onPick={setPrompt} />
      </StepLayout>
    )
  }

  const go = () => {
    if (choice === 'example') setExamples(true)
    else if (choice === 'tour') onTour()
    else if (choice === 'own') onOwn()
    else onFinish()
  }
  // The button says what it does: with nothing picked it closes setup, so
  // it reads Close setup, with no forward arrow (it was a Finish that looked
  // like the next step and closed the wizard without a word).
  const label = preparing
    ? 'Preparing the tour…'
    : choice === 'example'
      ? 'Choose a project'
      : choice === 'tour'
        ? 'Start the tour'
        : choice === 'own'
          ? 'Explore on my own'
          : 'Close setup'

  return (
    <StepLayout
      centered
      onBack={onBack}
      backDisabled={preparing}
      footer={
        <Button disabled={preparing} onClick={go}>
          {preparing ? (
            <LoaderCircle
              className="animate-spin motion-reduce:animate-none"
              aria-hidden
            />
          ) : null}
          {label}
          {choice !== null && !preparing ? <ArrowRight aria-hidden /> : null}
        </Button>
      }
    >
      <StepHeader
        title="Choose where to start"
        lead={
          connected
            ? undefined
            : 'Connect a model first. The model picker in the composer connects one any time.'
        }
      />
      <div
        role="radiogroup"
        aria-label="Where to start"
        tabIndex={-1}
        className={PICK_LIST}
        onKeyDown={group.onKeyDown}
      >
        <Pick
          order={0}
          checked={choice === 'example'}
          tabbable={group.tabbable('example')}
          disabled={!can('example')}
          onPick={() => setPicked('example')}
          buttonRef={group.register('example')}
          lead={<Lead icon={Hammer} />}
          title="Build an example project"
          body="See what iii and its harness can do by building a small project in minutes."
          note={
            !connected
              ? 'Needs a connected model. Go Back to connect one.'
              : prompts !== null && count === 0
                ? 'This project has no example projects yet.'
                : undefined
          }
        />
        <Pick
          order={1}
          checked={choice === 'tour'}
          tabbable={group.tabbable('tour')}
          disabled={!can('tour')}
          onPick={() => setPicked('tour')}
          buttonRef={group.register('tour')}
          lead={<Lead icon={Route} />}
          title="Take the learn-iii tour"
          body="Learn how iii, the engine under this harness, does things differently."
          note={
            connected
              ? undefined
              : 'Needs a connected model. Go Back to connect one.'
          }
        />
        <Pick
          order={2}
          checked={choice === 'own'}
          tabbable={group.tabbable('own')}
          disabled={!can('own')}
          onPick={() => setPicked('own')}
          buttonRef={group.register('own')}
          lead={<Lead icon={Compass} />}
          title="Explore on my own"
          body="Close setup and start a chat of your own."
        />
      </div>
      {tour.kind === 'preparing' ? (
        <TourProgress adding={tour.adding} note={tour.note} />
      ) : null}
      {tour.kind === 'failed' ? (
        <p
          role="alert"
          className="-mt-2 px-1 text-pretty text-sm leading-5 text-alert-strong"
        >
          The tour could not start: {tour.error}
        </p>
      ) : null}
      {failedKits.map((install) => (
        <div
          key={install.kit}
          role="status"
          aria-live="polite"
          className="-mt-2 flex items-center justify-between gap-3 px-1 text-pretty text-sm leading-5 text-alert-strong"
        >
          <span className="min-w-0">
            The {install.kit} kit could not be installed
            {install.message ? `: ${install.message}` : '.'}
          </span>
          <Button
            size="sm"
            variant="outline"
            className="shrink-0"
            onClick={() => onRetryKit(install.kit)}
          >
            Try again
          </Button>
        </div>
      ))}
    </StepLayout>
  )
}

/**
 * What getting the tour ready is doing, said while it does it: the tour
 * lives in a registry worker that is added to this project's
 * worker-compose.yaml (with whatever it needs) the first time, which is a
 * real change to the project, not a quiet one.
 */
function TourProgress({ adding, note }: { adding?: string; note?: string }) {
  return (
    <div
      role="status"
      aria-live="polite"
      className="-mt-2 flex flex-col gap-0.5 px-1 text-pretty text-sm leading-5"
    >
      <span className="text-ink">
        {adding
          ? `Adding the ${adding} worker from the registry to this project, with the workers it needs.`
          : 'Loading the tour.'}
      </span>
      {note ? (
        <span className="truncate text-muted-foreground">{note}</span>
      ) : null}
    </div>
  )
}
