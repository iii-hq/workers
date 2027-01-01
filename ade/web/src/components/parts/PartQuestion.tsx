import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { usePart } from '@/hooks/use-part-choices'
import type { PartKind, PartOffer } from '@/lib/parts/part-kind'

/** It may come up under the pointer: a press this early meant something else. */
const TOO_EARLY_MS = 500

/**
 * A worker's look that was chosen somewhere else. The console's own is drawn
 * until the person says so here, and one question stands here at a time.
 */
export function PartQuestion({ kinds }: { kinds: readonly PartKind[] }) {
  const [first, ...rest] = kinds
  const question = usePart(first).question
  if (!question)
    return rest.length > 0 ? (
      <PartQuestion key={rest[0].entry} kinds={rest} />
    ) : null
  return (
    <Asks
      key={`${first.entry} ${question.key} ${question.revision}`}
      question={question}
      onAnswer={first.answer}
    />
  )
}

function Asks({
  question,
  onAnswer,
}: {
  question: PartOffer
  onAnswer: (yes: boolean) => void
}) {
  const [since] = useState(() => performance.now())
  const answer = (yes: boolean) => {
    if (performance.now() - since >= TOO_EARLY_MS) onAnswer(yes)
  }
  return (
    <div
      role="status"
      className="flex flex-col gap-1 border-t border-border px-4 py-2 text-xs text-ink-faint"
    >
      <span className="wrap-anywhere">
        Another device or program chose {question.title} ({question.path}). Use
        it here too?
      </span>
      <span className="flex gap-1">
        <Button variant="quiet" size="xs" onClick={() => answer(true)}>
          Use it
        </Button>
        <Button variant="quiet" size="xs" onClick={() => answer(false)}>
          No
        </Button>
      </span>
    </div>
  )
}
