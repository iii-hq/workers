/* From T3 Code (https://github.com/pingdotgg/t3code, commit c97991e97859), MIT,
   Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. */
/* The question's part of its ComposerPrimaryActions.tsx: what stands in the
   composer in place of send. */
import { type PointerEvent, useEffect, useState } from 'react'
import { Button } from '@/components/ui/Button'

interface PendingQuestionActionsProps {
  questionIndex: number
  isLastQuestion: boolean
  /** The question on screen has an answer. */
  canAdvance: boolean
  /** Every question has one. */
  isComplete: boolean
  isResponding: boolean
  /** The chat can take no answer now. */
  disabled: boolean
  /** Stop was clicked and hasn't landed yet. */
  stopping: boolean
  onPrevious: () => void
  onAdvance: () => void
}

/** The caret stays in the answer, and a phone's keyboard open. */
const preventPointerFocus = (event: PointerEvent) => event.preventDefault()

// The action that takes Stop's place ignores clicks this long, so repeat Stop clicks can't submit.
const STOP_LANDED_CLICK_GUARD_MS = 500

function useStopLanded(stopping: boolean): boolean {
  const [before, setBefore] = useState(stopping)
  const [landed, setLanded] = useState(false)
  if (before !== stopping) {
    setBefore(stopping)
    setLanded(!stopping)
  }
  useEffect(() => {
    if (!landed) return
    const timer = setTimeout(() => setLanded(false), STOP_LANDED_CLICK_GUARD_MS)
    return () => clearTimeout(timer)
  }, [landed])
  return landed
}

function label(
  { isLastQuestion, isResponding, questionIndex }: PendingQuestionActionsProps,
  compact: boolean,
): string {
  if (isResponding) return 'Submitting…'
  if (compact) return isLastQuestion ? 'Submit' : 'Next'
  if (!isLastQuestion) return 'Next question'
  return questionIndex > 0 ? 'Submit answers' : 'Submit answer'
}

export function PendingQuestionActions(props: PendingQuestionActionsProps) {
  const { isLastQuestion, isResponding, isComplete, canAdvance } = props
  const locked = props.disabled || isResponding
  const stopLanded = useStopLanded(props.stopping)
  return (
    <div className="flex shrink-0 items-center justify-end gap-1.5">
      {props.questionIndex > 0 ? (
        <Button
          size="sm"
          variant="secondary"
          onPointerDown={preventPointerFocus}
          onClick={props.onPrevious}
          disabled={locked}
          aria-label="Previous question"
        >
          <span className="@max-[36rem]:hidden">Previous</span>
          <span aria-hidden className="hidden @max-[36rem]:inline">
            ‹
          </span>
        </Button>
      ) : null}
      <Button
        size="sm"
        onPointerDown={preventPointerFocus}
        onClick={() => {
          if (!stopLanded) props.onAdvance()
        }}
        disabled={locked || !(isLastQuestion ? isComplete : canAdvance)}
        aria-label={label(props, false)}
      >
        <span className="@max-[36rem]:hidden">{label(props, false)}</span>
        <span aria-hidden className="hidden @max-[36rem]:inline">
          {label(props, true)}
        </span>
      </Button>
    </div>
  )
}
