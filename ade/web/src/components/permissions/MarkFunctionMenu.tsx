import { ChevronDown } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { reasonOf } from '@/lib/backend/approval-gate-config'
import {
  type LastingAnswer,
  loadMarkOffer,
  type MarkChange,
  type MarkEffect,
  type MarkedCall,
  type MarkOffer,
  type MarkResult,
  markFunction,
  undoMark,
} from '@/lib/backend/mark-function'
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'

const ANSWERS: Record<
  LastingAnswer,
  { label: string; detail: string; saved: string }
> = {
  always_ask: {
    label: 'Always ask me about this',
    detail:
      'It waits for you in every mode and every chat, except where you chose "approve always".',
    saved:
      'Saved. It asks you from the next call on, in every chat except where you approved it always.',
  },
  runs_unasked: {
    label: "Doesn't need me from now on",
    detail:
      "Its worker says that it needs nobody. It runs without asking, in every chat. Your deny rules and a chat's own limits still count.",
    saved:
      'Saved. It doesn\'t ask from the next call on, except in chats with limits of their own. To take that back later, put it under "Always ask me" in Settings.',
  },
}

type Offer =
  | { state: 'loading' }
  | { state: 'failed'; reason: string }
  | { state: 'ready'; offer: MarkOffer }

type Outcome =
  | { state: 'saving' }
  | { state: 'saved'; answer: LastingAnswer; result: MarkResult }
  /** `change` is still there to undo when the undo failed. */
  | { state: 'undone'; result: MarkResult; change: MarkChange }

const GATE = { load: loadMarkOffer, mark: markFunction, undo: undoMark }

interface Question {
  answer: LastingAnswer
  effect: MarkEffect
  /** It was another one before. */
  again: boolean
}

const WRITES = 'configuration::set, ensure, register and migrate'

/** What an answer changes besides, in sentences. */
function effects(effect: MarkEffect): string[] {
  const { asksOff, answersOff, configurationDenied } = effect
  const texts: string[] = []
  if (asksOff.length > 0)
    texts.push(
      `It comes off your "Always ask me" list (${asksOff.join(', ')}).`,
    )
  if (answersOff.length > 0)
    texts.push(
      `Your earlier "Doesn't need me" goes (${answersOff.join(', ')}).`,
    )
  if (configurationDenied)
    texts.push(
      `Agents can then no longer call ${WRITES}.`,
    )
  return texts
}

/**
 * On a call that waits for a person: what holds for its function from the
 * next call on, in every chat. It answers no call that waits already. Give it
 * the call's id as `key`.
 */
export function MarkFunctionMenu({
  call,
  gate = GATE,
}: {
  call: MarkedCall
  /** Reads and writes the approval gate's entry; stories bring their own. */
  gate?: typeof GATE
}) {
  const [offer, setOffer] = useState<Offer>({ state: 'loading' })
  const [outcome, setOutcome] = useState<Outcome | null>(null)
  const [asking, setAsking] = useState(false)
  /** Kept while its dialog closes. */
  const [question, setQuestion] = useState<Question | null>(null)
  /** An undo that waits for a yes, kept while its dialog closes. */
  const [opening, setOpening] = useState<MarkChange | null>(null)
  const [askingUndo, setAskingUndo] = useState(false)
  const { functionId, namespace } = call
  const saving = outcome?.state === 'saving'

  const load = async () => {
    setOffer({ state: 'loading' })
    try {
      setOffer({ state: 'ready', offer: await gate.load(call) })
    } catch (error) {
      setOffer({ state: 'failed', reason: reasonOf(error) })
    }
  }

  /** Nothing was written when a call fails that way. */
  const failed = (error: unknown): MarkResult => ({
    notSaved: reasonOf(error),
    notice: null,
    known: true,
    changed: false,
    made: false,
    change: null,
  })

  const ask = (answer: LastingAnswer, effect: MarkEffect, again: boolean) => {
    setQuestion({ answer, effect, again })
    setAsking(true)
  }

  const save = async (answer: LastingAnswer, effect: MarkEffect) => {
    setOutcome({ state: 'saving' })
    const result = await gate.mark(call, answer, effect).catch(failed)
    setOutcome({ state: 'saved', answer, result })
    if (!result.changed) return
    const now = await gate.load(call).then(
      (offers) => offers[answer],
      () => '',
    )
    if (typeof now !== 'string') ask(answer, now, true)
  }

  const undo = async (change: MarkChange, mayOpen = false) => {
    const before = outcome
    setOutcome({ state: 'saving' })
    const result = await gate.undo(change, mayOpen).catch(failed)
    if (result.opens) {
      // Nothing was written: the answer stands until the person says yes.
      setOutcome(before)
      setOpening(change)
      setAskingUndo(true)
      return
    }
    setOutcome({ state: 'undone', result, change })
  }

  const choose = (answer: LastingAnswer, effect: MarkEffect) => {
    if (answer === 'runs_unasked') ask(answer, effect, false)
    else void save(answer, effect)
  }

  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2 font-inter">
      <DropdownMenu
        onOpenChange={(open) => {
          if (open) void load()
        }}
      >
        <DropdownMenuTrigger
          disabled={saving}
          render={<Button type="button" variant="ghost" />}
        >
          From now on
          <ChevronDown data-icon="inline-end" aria-hidden />
        </DropdownMenuTrigger>
        <DropdownMenuContent className="max-w-80">
          <Answers offer={offer} onChoose={choose} />
          <p className="px-1.5 pt-1 pb-0.5 text-pretty text-xs text-muted-foreground">
            Counts from the next call. This call, and any other that waits
            already, still needs your answer.
          </p>
        </DropdownMenuContent>
      </DropdownMenu>
      <OutcomeLine outcome={outcome} onUndo={undo} />
      {question ? (
        <ConfirmDialog
          open={asking}
          onOpenChange={setAsking}
          {...questionText(question, functionId, namespace)}
          onConfirm={() => void save(question.answer, question.effect)}
        />
      ) : null}
      {opening ? (
        <ConfirmDialog
          open={askingUndo}
          onOpenChange={setAskingUndo}
          title="Undo, and let agents change settings?"
          description={`It's the last entry on the lists that keep agents out of the settings. Without it, agents can call ${WRITES} again.`}
          confirmLabel="Undo"
          tone="danger"
          onConfirm={() => void undo(opening, true)}
        />
      ) : null}
    </div>
  )
}

function questionText(
  { answer, effect, again }: Question,
  functionId: string,
  namespace = '',
) {
  const text = (...sentences: string[]) =>
    [
      ...(again ? ['This changed meanwhile.'] : []),
      ...sentences,
      ...effects(effect),
    ].join(' ')
  if (answer === 'always_ask')
    return {
      title: `Always ask about ${functionId}?`,
      description: text(
        `From the next call on, ${functionId} waits for you in every mode and every chat, except where you approved it always.`,
      ),
      confirmLabel: 'Always ask me',
    }
  return {
    title: `Let ${functionId} run without asking?`,
    description: text(
      `From the next call on, ${functionId} in namespace ${namespace} runs without asking in every chat, whatever the agent gives it, unless one of your rules denies the call.`,
      'This also counts for another worker that registers the same function there later.',
      'A chat with limits of its own can still ask, and if its worker says later that it needs a person, it asks again in Manual and Auto, except in chats where you approved it always.',
      'If its worker only takes back that it needs nobody, it stays like this until you change it in Settings.',
    ),
    confirmLabel: "Don't ask again",
    tone: 'danger' as const,
  }
}

function Answers({
  offer,
  onChoose,
}: {
  offer: Offer
  onChoose: (answer: LastingAnswer, effect: MarkEffect) => void
}) {
  if (offer.state === 'loading')
    return (
      <p role="status" className="px-1.5 py-1 text-sm text-muted-foreground">
        Loading
      </p>
    )
  if (offer.state === 'failed')
    return (
      <p
        role="alert"
        className="px-1.5 py-1 text-pretty text-sm text-destructive [overflow-wrap:anywhere]"
      >
        Not loaded: {offer.reason}
      </p>
    )
  const items = (['always_ask', 'runs_unasked'] as const).map((answer) => {
    const { label, detail } = ANSWERS[answer]
    const effect = offer.offer[answer]
    if (typeof effect === 'string')
      return (
        <p
          key={answer}
          className="px-1.5 py-1 text-pretty text-xs text-muted-foreground [overflow-wrap:anywhere]"
        >
          "{label}" isn't possible here. {effect}
        </p>
      )
    return (
      <DropdownMenuItem key={answer} onClick={() => onChoose(answer, effect)}>
        <span className="flex min-w-0 flex-col">
          <span>{label}</span>
          <span className="text-pretty text-xs text-muted-foreground">
            {/* What the other answer changes is asked about. */}
            {answer === 'always_ask'
              ? [detail, ...effects(effect)].join(' ')
              : detail}
          </span>
        </span>
      </DropdownMenuItem>
    )
  })
  const inSettings = Object.values(offer.offer).some(
    (effect) => typeof effect === 'string' && effect.includes('Settings'),
  )
  if (!inSettings) return items
  return (
    <>
      {items}
      <DropdownMenuItem
        onClick={() =>
          openGeneralSettingsRow([
            GENERAL_ANCHOR.alwaysAsk,
            GENERAL_ANCHOR.permissions,
          ])
        }
      >
        Open Settings
      </DropdownMenuItem>
    </>
  )
}

function outcomeText(outcome: Exclude<Outcome, { state: 'saving' }>): string {
  const { notSaved, known, made } = outcome.result
  const undone = outcome.state === 'undone'
  if (notSaved && !known)
    return `Not known to be ${undone ? 'undone' : 'saved'}: ${notSaved}`
  if (notSaved) return `${undone ? 'Not undone' : 'Not saved'}: ${notSaved}`
  if (undone) return 'Undone.'
  return made
    ? ANSWERS[outcome.answer].saved
    : 'Nothing to change: it was set that way already.'
}

function OutcomeLine({
  outcome,
  onUndo,
}: {
  outcome: Outcome | null
  onUndo: (change: MarkChange) => void
}) {
  if (!outcome) return null
  if (outcome.state === 'saving')
    return (
      <p role="status" className="text-sm text-muted-foreground">
        Saving
      </p>
    )
  const { notSaved, notice, change } = outcome.result
  const undoable =
    outcome.state === 'undone' ? (notSaved ? outcome.change : null) : change
  return (
    <>
      <div
        role={notSaved || notice ? 'alert' : 'status'}
        className="flex min-w-0 flex-col gap-1 text-pretty text-sm [overflow-wrap:anywhere]"
      >
        <p className={notSaved ? 'text-destructive' : 'text-muted-foreground'}>
          {outcomeText(outcome)}
        </p>
        {notice ? <p className="text-destructive">{notice}</p> : null}
      </div>
      {undoable ? (
        <Button
          type="button"
          variant="outline"
          onClick={() => onUndo(undoable)}
        >
          Undo
        </Button>
      ) : null}
    </>
  )
}
