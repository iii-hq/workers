/* From T3 Code (https://github.com/pingdotgg/t3code, commit c97991e97859), MIT,
   Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. */
import {
  memo,
  type RefObject,
  useEffect,
  useEffectEvent,
  useId,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { flushSync } from 'react-dom'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/shadcn/collapsible'
import { ComposerBanner } from '@/components/ui/ComposerBanner'
import { Kbd } from '@/components/ui/Kbd'
import { Pressable } from '@/components/ui/Pressable'
import { useStableCallback } from '@/hooks/use-stable-callback'
import { Markdown } from '@/lib/markdown'
import { isSendEvent, loadSendKey } from '@/lib/send-key'
import { cn } from '@/lib/utils'
import type { PendingUserInput } from './pending-user-inputs'
import type { PendingUserInputDraftAnswer } from './pendingUserInput'
import { derivePendingUserInputProgress } from './pendingUserInputProgress'
import {
  isAnswerBox,
  optionKeyLabel,
  optionKeysAt,
  optionPicked,
} from './question-keys'
import { CheckboxMark, OptionRadio } from './question-marks'

/** Single line breaks stay breaks, as the agent wrote them. */
const LINE_BREAKS = 'break-words [&_p]:whitespace-pre-line'

interface PendingUserInputPanelProps {
  pendingUserInputs: readonly PendingUserInput[]
  /** The chat it belongs to; its composer is the answer box. */
  chatRef: RefObject<HTMLElement | null>
  disabled?: boolean
  respondingRequestIds: readonly string[]
  answers: Record<string, PendingUserInputDraftAnswer>
  questionIndex: number
  /** False when the option could not be taken; the panel then neither selects nor advances. */
  onToggleOption: (questionId: string, optionValue: string) => boolean
  onAdvance: () => void
  onDismiss: (requestId: string) => void
  /** Said under the options, and folded away with them. */
  footnote?: string
}

export const ComposerPendingUserInputPanel = memo(
  function ComposerPendingUserInputPanel({
    pendingUserInputs,
    respondingRequestIds,
    ...props
  }: PendingUserInputPanelProps) {
    const activePrompt = pendingUserInputs[0]
    if (!activePrompt) return null
    return (
      <ComposerPendingUserInputCard
        key={activePrompt.requestId}
        prompt={activePrompt}
        isResponding={respondingRequestIds.includes(activePrompt.requestId)}
        {...props}
      />
    )
  },
)

function ComposerPendingUserInputCard({
  prompt,
  chatRef,
  disabled = false,
  isResponding,
  answers,
  questionIndex,
  onToggleOption,
  onAdvance,
  onDismiss,
  footnote,
}: Omit<
  PendingUserInputPanelProps,
  'pendingUserInputs' | 'respondingRequestIds'
> & {
  prompt: PendingUserInput
  isResponding: boolean
}) {
  const responseDisabled = disabled || isResponding
  const autoAdvanceTimerRef = useRef<number | null>(null)
  const optionsRef = useRef<HTMLFieldSetElement>(null)
  /** The question and its options, each in a scroll area that takes the focus. */
  const bodyRef = useRef<HTMLDivElement>(null)
  const questionTextId = useId()
  const advance = useStableCallback(onAdvance)
  const [optimisticSingleSelect, setOptimisticSingleSelect] = useState<{
    questionId: string
    optionValue: string
  } | null>(null)
  const [collapsedQuestionId, setCollapsedQuestionId] = useState<string | null>(
    null,
  )
  const progress = derivePendingUserInputProgress(
    prompt.questions,
    answers,
    questionIndex,
  )
  const activeQuestion = progress.activeQuestion
  const customAnswerActive = progress.customAnswer.trim().length > 0
  const isCollapsed =
    collapsedQuestionId !== null && collapsedQuestionId === activeQuestion?.id

  if (
    optimisticSingleSelect &&
    activeQuestion &&
    !activeQuestion.multiSelect &&
    (optimisticSingleSelect.questionId !== activeQuestion.id ||
      (!customAnswerActive &&
        progress.selectedOptionValues.includes(
          optimisticSingleSelect.optionValue,
        )))
  ) {
    setOptimisticSingleSelect(null)
  }

  // The timer ends when the question changes, input is disabled, or the panel goes.
  // biome-ignore lint/correctness/useExhaustiveDependencies: another question on screen ends the wait for this one.
  useEffect(
    () => () => {
      if (autoAdvanceTimerRef.current !== null) {
        window.clearTimeout(autoAdvanceTimerRef.current)
        autoAdvanceTimerRef.current = null
      }
    },
    [activeQuestion?.id, responseDisabled],
  )

  // Words typed right after a pick take its place: they are not done with yet.
  useEffect(() => {
    if (!customAnswerActive || autoAdvanceTimerRef.current === null) return
    window.clearTimeout(autoAdvanceTimerRef.current)
    autoAdvanceTimerRef.current = null
    setOptimisticSingleSelect(null)
  }, [customAnswerActive])

  const handleOptionSelection = (questionId: string, optionValue: string) => {
    if (responseDisabled) return
    if (activeQuestion?.multiSelect) {
      onToggleOption(questionId, optionValue)
      return
    }
    if (!onToggleOption(questionId, optionValue)) return
    setOptimisticSingleSelect({ questionId, optionValue })
    if (autoAdvanceTimerRef.current !== null) {
      window.clearTimeout(autoAdvanceTimerRef.current)
    }
    autoAdvanceTimerRef.current = window.setTimeout(() => {
      autoAdvanceTimerRef.current = null
      const hadFocus =
        bodyRef.current?.contains(document.activeElement) ?? false
      flushSync(advance)
      // The next question replaces what was focused, so focus would fall to <body>.
      const options = optionsRef.current
      if (!hadFocus || !options || options.contains(document.activeElement)) {
        return
      }
      const next =
        options.querySelector<HTMLElement>('[aria-pressed="true"]') ??
        options.querySelector<HTMLElement>('button')
      next?.focus()
    }, 200)
  }

  const shortcutOptionCount =
    activeQuestion && !responseDisabled && !isCollapsed
      ? Math.min(activeQuestion.options.length, 9)
      : 0
  const keys = useSyncExternalStore(
    subscribeToDocumentFocus,
    () => optionKeysAt(document.activeElement, chatRef.current),
    () => null,
  )

  const onShortcut = useEffectEvent((event: KeyboardEvent) => {
    const digit = optionPicked(event, chatRef.current)
    if (!activeQuestion || digit === null || digit > shortcutOptionCount) return
    const option = activeQuestion.options[digit - 1]
    if (!option) return
    event.preventDefault()
    if (event.repeat) return
    handleOptionSelection(activeQuestion.id, option.value)
  })
  useEffect(() => {
    if (shortcutOptionCount === 0) return
    const handler = (event: KeyboardEvent) => onShortcut(event)
    document.addEventListener('keydown', handler)
    return () => document.removeEventListener('keydown', handler)
  }, [shortcutOptionCount])

  // Send in an empty box uses the selected option. Heard before the editor: by
  // the time it has sent its own text, the box is empty too.
  const onSend = useEffectEvent((event: KeyboardEvent) => {
    if (event.isComposing || event.keyCode === 229) return
    if (!isSendEvent(loadSendKey(), event)) return
    if (!isAnswerBox(event.target, chatRef.current)) return
    const files = progress.activeDraft?.attachmentCount ?? 0
    if (customAnswerActive || files > 0 || !progress.canAdvance) return
    event.preventDefault()
    event.stopPropagation()
    if (!event.repeat && !responseDisabled) onAdvance()
  })
  useEffect(() => {
    const handler = (event: KeyboardEvent) => onSend(event)
    document.addEventListener('keydown', handler, true)
    return () => document.removeEventListener('keydown', handler, true)
  }, [])

  if (!activeQuestion) return null

  return (
    <Collapsible
      open={!isCollapsed}
      data-question-panel={prompt.requestId}
      onOpenChange={(open) => {
        setCollapsedQuestionId(open ? null : activeQuestion.id)
      }}
    >
      <div className="flex min-w-0 items-center">
        <CollapsibleTrigger
          render={<ComposerBanner.Row render={<Pressable />} />}
          title={
            isCollapsed
              ? 'Show the question and its options'
              : 'Hide the question and its options'
          }
        >
          <ComposerBanner.Content>
            <span
              className={cn(
                'min-w-0 text-ink-faint',
                isCollapsed ? 'max-w-1/2 truncate' : 'break-words',
              )}
              dir="auto"
            >
              {activeQuestion.header}
            </span>
            {prompt.kind ? (
              <>
                <ComposerBanner.Separator />
                <span className="flex-none text-ink-faint capitalize">
                  {prompt.kind}
                </span>
              </>
            ) : null}
            {isCollapsed ? (
              <>
                <ComposerBanner.Separator />
                <span className="min-w-0 flex-1 truncate" dir="auto">
                  {activeQuestion.question}
                </span>
              </>
            ) : null}
          </ComposerBanner.Content>
          <ComposerBanner.Actions>
            {prompt.questions.length > 1 ? (
              <ComposerBanner.Count>
                {progress.questionIndex + 1}/{prompt.questions.length}
              </ComposerBanner.Count>
            ) : null}
            <ComposerBanner.ToggleIcon expanded={!isCollapsed} />
          </ComposerBanner.Actions>
        </CollapsibleTrigger>
        {prompt.dismissible ? (
          <ComposerBanner.Dismiss
            label="Dismiss question"
            tooltip="Dismiss question without answering"
            disabled={isResponding}
            onClick={() => onDismiss(prompt.requestId)}
          />
        ) : null}
      </div>
      <CollapsibleContent>
        {/* A new question starts at the top, not at the previous question's scroll offset. */}
        <ComposerBanner.ScrollGroup key={activeQuestion.id} ref={bodyRef}>
          {/* The options get their room first. A longer question shrinks to this height, at most half of the group, and scrolls; `basis-[content]` keeps a shorter one at its own. */}
          <div className="flex h-[min(5rem,20dvh)] shrink-999 basis-[content] flex-col">
            <ComposerBanner.Scroll>
              <ComposerBanner.Body>
                <div id={questionTextId} dir="auto">
                  <Markdown className={cn('pt-0.5 text-base', LINE_BREAKS)}>
                    {activeQuestion.question}
                  </Markdown>
                </div>
                {prompt.notes.map((note) => (
                  <p key={note} className="mt-1 break-words text-ink-faint">
                    {note}
                  </p>
                ))}
              </ComposerBanner.Body>
            </ComposerBanner.Scroll>
          </div>
          <ComposerBanner.Scroll>
            <ComposerBanner.Body>
              {/* Rows span the header row's width so the radios align with the question text and the shortcut column sits under the dismiss button. */}
              <fieldset
                ref={optionsRef}
                aria-labelledby={questionTextId}
                className="-ms-1.5 mt-1.5 min-w-0"
              >
                {activeQuestion.options.map((option, index) => {
                  const cap =
                    index < shortcutOptionCount
                      ? optionKeyLabel(index + 1, keys)
                      : null
                  const isSelected =
                    (optimisticSingleSelect?.questionId === activeQuestion.id &&
                      optimisticSingleSelect.optionValue === option.value) ||
                    (!customAnswerActive &&
                      progress.selectedOptionValues.includes(option.value))
                  // The preview sits outside the button: it can hold links, and a click on a single-select option advances.
                  return (
                    <div key={`${activeQuestion.id}:${option.value}`}>
                      <Pressable
                        aria-pressed={isSelected}
                        disabled={responseDisabled}
                        onClick={() =>
                          handleOptionSelection(activeQuestion.id, option.value)
                        }
                        className={cn(
                          'flex w-full items-start gap-2.5 rounded-md py-2.5 ps-1.5 pe-1 text-start focus-visible:ring-inset @2xl:py-1.5',
                          isSelected
                            ? 'text-ink'
                            : 'text-ink-faint hover:bg-surface-hover hover:text-ink',
                        )}
                      >
                        {/* The h-5 slots match the label's line box, so the indicator and shortcut stay on its first line. */}
                        <span className="pointer-events-none flex h-5 shrink-0 items-center">
                          {activeQuestion.multiSelect ? (
                            <CheckboxMark checked={isSelected} />
                          ) : (
                            <OptionRadio checked={isSelected} />
                          )}
                        </span>
                        <span className="flex min-w-0 flex-1 flex-col gap-0.5 break-words">
                          <span className="font-medium text-ink" dir="auto">
                            {option.label}
                            {option.recommended ? (
                              <span className="ms-2 text-xs font-normal text-ink-faint">
                                Recommended
                              </span>
                            ) : null}
                          </span>
                          {option.description &&
                          option.description !== option.label ? (
                            <span className="text-ink-faint" dir="auto">
                              {option.description}
                            </span>
                          ) : null}
                        </span>
                        {index < 9 ? (
                          <span className="flex h-5 min-w-6 shrink-0 items-center justify-end pointer-coarse:hidden">
                            {cap ? <Kbd>{cap}</Kbd> : null}
                          </span>
                        ) : null}
                      </Pressable>
                      {option.preview ? (
                        <div className="ps-8 pe-2 pb-1.5" dir="auto">
                          <Markdown
                            className={cn(
                              'text-sm text-ink-faint',
                              LINE_BREAKS,
                            )}
                          >
                            {option.preview}
                          </Markdown>
                        </div>
                      ) : null}
                    </div>
                  )
                })}
              </fieldset>
            </ComposerBanner.Body>
          </ComposerBanner.Scroll>
        </ComposerBanner.ScrollGroup>
        {footnote ? (
          <p className="px-3 pb-1.5 text-ink-faint">{footnote}</p>
        ) : null}
      </CollapsibleContent>
    </Collapsible>
  )
}

function subscribeToDocumentFocus(onChange: () => void) {
  document.addEventListener('focusin', onChange)
  document.addEventListener('focusout', onChange)
  return () => {
    document.removeEventListener('focusin', onChange)
    document.removeEventListener('focusout', onChange)
  }
}
