/** T3 Code's question panel and actions, fed from iii's stored question. */
import { type RefObject, useMemo, useSyncExternalStore } from 'react'
import { ComposerBanner } from '@/components/ui/ComposerBanner'
import { type AskEntry, canDismissAsk } from '@/lib/backend/ask-questions'
import {
  type QuestionDraft,
  readDraft,
  shownIndex,
  subscribeDrafts,
} from './answer-drafts'
import { PendingQuestionActions } from './ComposerPendingQuestionActions'
import { ComposerPendingUserInputPanel } from './ComposerPendingUserInputPanel'
import { panelAnswers, pendingUserInput } from './pending-user-inputs'
import { derivePendingUserInputProgress } from './pendingUserInputProgress'

/** Redraws at every change of one question's answers, not the whole chat. */
function useQuestionDraft(key: string): QuestionDraft {
  const read = () => readDraft(key)
  return useSyncExternalStore(subscribeDrafts, read, read)
}

const KEPT = 'Your unsent message is kept. It comes back after this question.'

/** What became of a question that closed other than the person meant. */
export function ClosedQuestionNotice({
  children,
  onDismiss,
}: {
  children: string
  onDismiss: () => void
}) {
  return (
    <ComposerBanner.Root role="status">
      <ComposerBanner.Row>
        <ComposerBanner.Content>{children}</ComposerBanner.Content>
        <ComposerBanner.Dismiss label="Dismiss notice" onClick={onDismiss} />
      </ComposerBanner.Row>
    </ComposerBanner.Root>
  )
}

export function ComposerQuestionPanel({
  draftKey,
  entry,
  chatRef,
  disabled,
  notice,
  messageKept,
  onToggleOption,
  onAdvance,
  onDismiss,
}: {
  draftKey: string
  entry: AskEntry
  chatRef: RefObject<HTMLElement | null>
  disabled: boolean
  /** About the question before this one. */
  notice: string | null
  /** An unsent message waits for the question to be done. */
  messageKept: boolean
  onToggleOption: (questionId: string, optionValue: string) => boolean
  onAdvance: () => void
  onDismiss: () => void
}) {
  const draft = useQuestionDraft(draftKey)
  const prompts = useMemo(
    () => [pendingUserInput(entry, canDismissAsk(entry))],
    [entry],
  )
  const answers = useMemo(() => panelAnswers(draft.answers), [draft.answers])
  return (
    <ComposerBanner.Root
      aria-label="Question from the agent"
      data-replaces-tray=""
    >
      <ComposerPendingUserInputPanel
        pendingUserInputs={prompts}
        chatRef={chatRef}
        disabled={disabled}
        respondingRequestIds={draft.sending ? [entry.questionId] : []}
        answers={answers}
        questionIndex={shownIndex(draft, entry.questions)}
        onToggleOption={onToggleOption}
        onAdvance={onAdvance}
        onDismiss={onDismiss}
        footnote={messageKept ? KEPT : undefined}
      />
      {draft.error && !draft.sending ? (
        <p role="alert" className="px-3 pb-1.5 break-words text-destructive">
          That did not get through. Try again. ({draft.error})
        </p>
      ) : null}
      {notice ? (
        <p role="status" className="px-3 pb-1.5 text-ink-faint">
          {notice}
        </p>
      ) : null}
    </ComposerBanner.Root>
  )
}

export function ComposerQuestionActions({
  draftKey,
  entry,
  disabled,
  stopping,
  onPrevious,
  onAdvance,
}: {
  draftKey: string
  entry: AskEntry
  disabled: boolean
  stopping: boolean
  onPrevious: () => void
  onAdvance: () => void
}) {
  const draft = useQuestionDraft(draftKey)
  const { questions } = pendingUserInput(entry, false)
  const progress = derivePendingUserInputProgress(
    questions,
    panelAnswers(draft.answers),
    draft.index,
  )
  return (
    <PendingQuestionActions
      questionIndex={progress.questionIndex}
      isLastQuestion={progress.isLastQuestion}
      canAdvance={progress.canAdvance}
      isComplete={progress.isComplete}
      isResponding={draft.sending}
      disabled={disabled}
      stopping={stopping}
      onPrevious={onPrevious}
      onAdvance={onAdvance}
    />
  )
}
