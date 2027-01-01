import {
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { useStableCallback } from '@/hooks/use-stable-callback'
import type { DraftAttachmentChange } from '@/lib/attachments/draft-attachments'
import type { AskQuestion } from '@/lib/backend/ask-questions'
import type { ChatBackend } from '@/lib/backend/types'
import { offerAnswers } from '@/lib/question-hosts'
import type { Attachment } from '@/types/chat'
import type { ComposerHost } from '../composer/host'
import {
  type AnswerDraft,
  draftKey,
  isClosed,
  readDraft,
  shownIndex,
  type Unsent,
  writeAnswer,
  writeDraft,
} from './answer-drafts'
import { answersWithFiles, changeFiles } from './answer-files'
import {
  ClosedQuestionNotice,
  ComposerQuestionActions,
  ComposerQuestionPanel,
} from './ComposerQuestion'
import { answerHost, messageHost, type NoSends } from './composer-hosts'
import type { MessageAddition } from './message-draft'
import { askAnswer, askAnswers, panelQuestion } from './pending-user-inputs'
import {
  setPendingUserInputCustomAnswer,
  togglePendingUserInputOptionSelection,
} from './pendingUserInput'
import { gateMessages } from './question-gate'
import { isAnswerBox } from './question-keys'
import { onDelivered, useAnswerDelivery } from './use-answer-delivery'
import { useInsertsIntoMessage } from './use-inserts-into-message'
import { useSendAfterChange } from './use-question-closed'
import { useQuestionEntries } from './use-question-entries'
import { type ShownQuestion, useShownQuestion } from './use-shown-question'
import { useComposerTypingGuard } from './useComposerTypingGuard'

interface ComposerQuestionsOptions {
  /** The chat's own composer. */
  host: ComposerHost
  backend: Pick<ChatBackend, 'questions' | 'onAskChanged'>
  /** The chat has a session and can be written in. */
  enabled: boolean
  /** Its transcript and saved draft are being read. Again after a lost
   *  connection, when that is no reason to take the question away. */
  loading: boolean
  /** Changes at a turn's start and end. */
  turnBoundary: unknown
  /** Goes up whenever the chat writes into the unsent message itself. */
  generation: number
  /** The chat's element (`data-chat-session-id`). */
  chatRef: RefObject<HTMLElement | null>
  /** A caret brings up a keyboard here. */
  touch: boolean
  /** Whether the chat's model sees pictures, when that is known. */
  seesPictures: () => boolean | undefined
  /** The chat's unsent message. */
  getMessage: () => { text?: string; attachments?: readonly Attachment[] }
  /** Put this at the end of it, in every open box of the chat. */
  addToMessage: (addition: MessageAddition) => void
  /** Send a message of its own, or hold it until the chat can. */
  sendMessage: (text: string) => void
  /** Say this in the chat. */
  notify: (text: string) => void
  announce: (text: string) => void
}

interface ComposerQuestions {
  /** Whether a stored question has the composer. */
  asking: boolean
  /** Whether this question is the composer's to show, not a card's. */
  takes: (questionId: string) => boolean
  /** Goes right above the composer. */
  panel: ReactNode
  composerKey: string
  /** For the composer on screen: the message's, or the answer's. */
  host: ComposerHost
}

const TOO_MANY_PICTURES =
  'Not all pictures fit into one answer. The agent gets the rest as files it can open.'

const filesStamp = (files: readonly Attachment[] = []) =>
  files.map((file) => file.id).join()

const CHOOSE = 'Choose an option above'
const CARD_FIRST =
  'Claude Code waits for your answer in the chat. A message sent now would count as it, so yours is kept.'
const ASIDE = 'The agent asks. Press Tab to answer.'

function placeholderFor(question: AskQuestion, sending: boolean): string {
  if (sending) return 'Submitting…'
  if (!question.freeText) return CHOOSE
  if (question.options.length === 0) return 'Type your answer'
  return 'Type your own answer, or leave this blank to use the selected option'
}

/**
 * Gives the composer to the agent's open question. The unsent message steps
 * aside: it stays in the chat's draft while a composer of its own takes the
 * answer, and comes back the moment the question is closed. Works through the
 * host alone, so it does for every composer.
 */
export function useComposerQuestions(
  options: ComposerQuestionsOptions,
): ComposerQuestions {
  const { host, backend, generation, chatRef } = options
  const { sessionId, composerId } = host.chat
  const [opened, setOpened] = useState(!options.loading)
  if (!opened && !options.loading) setOpened(true)
  const enabled = options.enabled && opened
  const { questions } = backend
  const addToMessage = useStableCallback(options.addToMessage)
  const sendMessage = useStableCallback(options.sendMessage)
  const notify = useStableCallback(options.notify)

  /** Unless another window already put it there. */
  const giveBack = useStableCallback((unsent: Unsent) => {
    const message = options.getMessage()
    const words = `\n\n${message.text?.trim() ?? ''}\n\n`
    const text = words.includes(`\n\n${unsent.text}\n\n`) ? '' : unsent.text
    const there = new Set(message.attachments?.map((file) => file.attachmentId))
    const attachments = unsent.attachments.filter(
      (file) => !file.attachmentId || !there.has(file.attachmentId),
    )
    if (text || attachments.length > 0) addToMessage({ text, attachments })
  })

  const guard = useComposerTypingGuard(chatRef)
  const { notice, forgetNotice, onEntries, deliver, closedHere } =
    useAnswerDelivery({ sessionId, giveBack, notify })
  const { entries, cardTakesMessages, failed, refresh } = useQuestionEntries({
    backend,
    sessionId,
    enabled,
    refreshKey: options.turnBoundary,
    onRead: onEntries,
  })
  useEffect(() => onDelivered(sessionId, refresh), [sessionId, refresh])
  const offered = enabled && !failed && questions !== undefined
  // By content: every read brings new objects for the same questions.
  const known = entries?.map((each) => each.questionId).join('\n') ?? ''
  useEffect(() => {
    if (!offered || !known) return
    return offerAnswers(sessionId, known.split('\n'))
  }, [offered, sessionId, known])

  const [reseeds, setReseeds] = useState(0)
  const hasMessage = useStableCallback(() => isWritten(options.getMessage()))
  const { shown, read, waiting } = useShownQuestion({
    entries,
    enabled,
    guard,
    sessionId,
    chatRef,
    generation,
    reseeds,
    touch: options.touch,
    hasMessage,
  })
  // For a box that was replaced: its own `read` goes by what was asked then.
  const readNow = useStableCallback(read)
  const { questionId, index, sending } = shown
  const entry = entries?.find((each) => each.questionId === questionId) ?? null
  const question = entry?.questions[index] ?? null
  const { landed, hint, forgetHint } = useSendAfterChange({
    questionId,
    index,
    chatRef,
    guard,
    closedHere,
    hasMessage,
  })
  const messageKept = useMessageKept(options.getMessage, questionId, generation)

  const words = question?.question
  const { announce } = options
  // biome-ignore lint/correctness/useExhaustiveDependencies: said once for each question, whatever it says.
  useEffect(() => {
    if (words) announce(`The agent asks: ${words}`)
  }, [questionId, index, words, announce])

  const takesMessages = useStableCallback(
    () =>
      enabled &&
      (cardTakesMessages ||
        (entries ?? []).some(
          (each) =>
            each.phase === 'waiting' &&
            !each.waitsOnAgent &&
            !each.keepWorking &&
            !isClosed(draftKey(sessionId, each.questionId)),
        )),
  )
  // The card stands in the chat already: what's missing is why nothing went.
  const [cardHint, setCardHint] = useState(false)
  if (cardHint && !cardTakesMessages) setCardHint(false)
  const { onSend } = guard
  const show = useStableCallback(() => {
    onSend()
    setCardHint(cardTakesMessages)
  })
  useLayoutEffect(
    () => gateMessages(sessionId, { takesMessages, show }),
    [sessionId, takesMessages, show],
  )

  useInsertsIntoMessage({
    composerId,
    asking: questionId !== null,
    waiting: waiting || cardTakesMessages,
    addToMessage,
    sendMessage,
    notify,
  })
  const box = useAnswerBox(shown, sessionId, chatRef, setReseeds)
  /** Files an answer box has said it holds: a late one is none of them. */
  const boxFiles = useRef(new Set<string>())
  const [noSends] = useState<NoSends>(() => ({
    heldSends: { current: [] },
    claimDraftSend: () => undefined,
  }))

  /** On to the next question; the last one sends. */
  const advance = useStableCallback(() => {
    if (!entry || !questions) return
    const key = draftKey(sessionId, entry.questionId)
    const { answers, ...draft } = readDraft(key)
    const at = shownIndex({ ...draft, answers }, entry.questions)
    if (!askAnswer(entry.questions[at], answers[at])) return
    if (at < entry.questions.length - 1) {
      writeDraft(key, { index: at + 1, error: null })
      return
    }
    if (!askAnswers(entry.questions, answers)) {
      const open = entry.questions.findIndex(
        (q, i) => !askAnswer(q, answers[i]),
      )
      writeDraft(key, { index: open })
      return
    }
    const sees = options.seesPictures()
    onSend()
    void deliver(
      key,
      async () => {
        const { answers: sent, unseen } = await answersWithFiles(
          sessionId,
          key,
          entry,
          sees,
        )
        if (unseen > 0) notify(TOO_MANY_PICTURES)
        return sent
      },
      (sent) => questions.answer(sessionId, entry, sent ?? []),
    )
  })

  const dismiss = useStableCallback(() => {
    if (!entry || !questions) return
    onSend()
    void deliver(
      draftKey(sessionId, entry.questionId),
      async () => null,
      () => questions.close(sessionId, entry),
    )
  })

  const previous = useStableCallback(() => {
    if (!questionId) return
    const at = Math.max(index - 1, 0)
    writeDraft(draftKey(sessionId, questionId), { index: at, error: null })
  })

  const toggleOption = useStableCallback((id: string, label: string) => {
    if (!entry) return false
    const at = Number(id)
    const key = draftKey(sessionId, entry.questionId)
    const answer = readDraft(key).answers[at] ?? {}
    const text = answer.customAnswer?.trim() ?? ''
    const attachments = [...(answer.files ?? [])]
    // The option replaces what was written. That is the person's, so it goes
    // into their message instead of vanishing.
    const displaced = text !== '' || attachments.length > 0
    if (displaced) addToMessage({ text, attachments })
    writeAnswer(
      key,
      at,
      togglePendingUserInputOptionSelection(
        panelQuestion(entry.questions[at], at),
        answer,
        label,
      ),
      displaced,
    )
    return true
  })

  /** Files the message had in this view: a late one is none of them. */
  const messageFiles = useRef(new Set<string>())
  const isMounted = useRef(false)
  useLayoutEffect(() => {
    isMounted.current = true
    return () => {
      isMounted.current = false
    }
  }, [])
  useLayoutEffect(() => {
    for (const file of host.draft.initialAttachments ?? []) {
      messageFiles.current.add(file.id)
    }
  })
  const messageFilesChanged = useStableCallback(
    (
      box: { shown: ShownQuestion; generation: number },
      attachments: Attachment[],
      change: DraftAttachmentChange,
    ) => {
      const names = messageFiles.current
      const late = attachments.filter((file) => !names.has(file.id))
      for (const file of late) names.add(file.id)
      // The message has a new box after every question, too.
      const isOnScreen =
        isMounted.current &&
        box.generation === generation &&
        box.shown === read()
      if (change.reason === 'attach' && !isOnScreen) {
        // Read from the disk only now, after the box was replaced. The message
        // may have got and lost others since: only the late one joins it.
        if (late.length > 0) addToMessage({ text: '', attachments: late })
        return
      }
      host.draft.onAttachmentsChange(attachments, change)
      // What a composer says once it has sent.
      if (change.reason === 'submit') forgetNotice()
    },
  )
  const onMessageFiles = useCallback<
    ComposerHost['draft']['onAttachmentsChange']
  >(
    (attachments, change) =>
      messageFilesChanged({ shown, generation }, attachments, change),
    [messageFilesChanged, shown, generation],
  )

  // The box of a question without words of one's own takes no caret, nor does
  // one that came over a message. The composer around it has the focus then: no
  // key answers from there, and the options are one step back.
  useLayoutEffect(() => {
    if (shown.sending || !(shown.aside || (shown.focus && shown.locked))) return
    if (document.activeElement !== document.body) return
    const shell = chatRef.current?.querySelector<HTMLElement>(
      'footer .composer-shell',
    )
    if (!shell) return
    shell.tabIndex = -1
    shell.setAttribute('role', 'group')
    shell.setAttribute('aria-label', shown.aside ? ASIDE : CHOOSE)
    shell.focus({ preventScroll: true })
  }, [shown, chatRef])

  const takes = useCallback(
    (id: string) => offered && known.split('\n').includes(id),
    [offered, known],
  )

  if (!entry || !question) {
    // Whether a message would be taken for an answer isn't known yet.
    const unread = offered && entries === null
    return {
      asking: false,
      takes,
      panel:
        (landed && hint) || notice || cardHint ? (
          <ClosedQuestionNotice
            onDismiss={() => {
              forgetHint()
              forgetNotice()
              setCardHint(false)
            }}
          >
            {(landed && hint) || notice || CARD_FIRST}
          </ClosedQuestionNotice>
        ) : null,
      composerKey: `message:${generation}`,
      host: messageHost(host, {
        draft: { ...host.draft, onAttachmentsChange: onMessageFiles },
        focus: shown.generation === generation ? shown.focus : undefined,
        noSends: waiting || cardTakesMessages ? noSends : null,
        unread,
        landed,
      }),
    }
  }

  const key = draftKey(sessionId, entry.questionId)
  // A composer that has just handed its text over reports the empty field it
  // leaves behind; by then another question, or none, is on screen. Not by the
  // stamp: a question that was left and is back has the same one.
  const isShown = () => readNow() === shown
  return {
    asking: true,
    takes,
    // Not the chat's own reasons to replace its composer: they write into the
    // message, which isn't here.
    composerKey: `question:${shown.stamp}`,
    panel: (
      <ComposerQuestionPanel
        draftKey={key}
        entry={entry}
        chatRef={chatRef}
        disabled={host.chat.blocked}
        notice={hint ?? notice}
        messageKept={messageKept}
        onToggleOption={toggleOption}
        onAdvance={advance}
        onDismiss={dismiss}
      />
    ),
    host: answerHost(host, {
      actions: (
        <ComposerQuestionActions
          draftKey={key}
          entry={entry}
          disabled={host.chat.blocked}
          stopping={host.send.stopping}
          onPrevious={previous}
          onAdvance={advance}
        />
      ),
      draft: {
        initialText: shown.seed.customAnswer ?? '',
        onTextChange: (text) => {
          if (!isShown()) return
          box.current.text = text
          const answer = readDraft(key).answers[index] ?? {}
          if (text === (answer.customAnswer ?? '')) return
          writeAnswer(key, index, {
            files: answer.files,
            ...setPendingUserInputCustomAnswer(
              panelQuestion(question, index),
              answer,
              text,
            ),
          })
        },
        initialAttachments: [...(shown.seed.files ?? [])],
        onAttachmentsChange: (attachments, { reason }) => {
          if (!isMounted.current || !isShown()) {
            // Read from the disk only now, after the box was replaced. The box
            // names the others too, or no longer: they have their place.
            if (reason !== 'attach') return
            const late = attachments.filter(
              ({ id }) =>
                !boxFiles.current.has(id) &&
                !shown.seed.files?.some((each) => each.id === id),
            )
            for (const file of late) boxFiles.current.add(file.id)
            if (!isClosed(key) && entry.takesFiles) {
              const { files = [] } = readDraft(key).answers[index] ?? {}
              if (late.length === 0) return
              changeFiles(sessionId, key, index, [...files, ...late])
              // A box with this answer, here or in another view of the chat,
              // would say that it holds the others alone.
              const draft = readDraft(key)
              if (shownIndex(draft, entry.questions) === index) {
                writeDraft(key, { seed: draft.seed + 1 })
              }
              return
            }
            if (late.length > 0) addToMessage({ text: '', attachments: late })
            return
          }
          for (const file of attachments) boxFiles.current.add(file.id)
          if (entry.takesFiles && question.freeText) {
            box.current.files = filesStamp(attachments)
            changeFiles(sessionId, key, index, attachments)
          } else if (attachments.length > 0) {
            // Dropped or pasted: there is no button for it.
            addToMessage({ text: '', attachments })
            setReseeds((count) => count + 1)
            notify('This answer takes no files. They are with your message.')
          }
        },
      },
      submit: advance,
      focus: shown.focus,
      noSends,
      placeholder: placeholderFor(question, sending),
      locked: sending || !question.freeText,
      takesFiles: entry.takesFiles && question.freeText,
    }),
  }
}

/**
 * What this view's answer box holds. The same question can be open in another
 * view of the chat: what was typed there shows here before the caret does, or
 * the next letter would save over it.
 */
function useAnswerBox(
  { stamp, questionId, index, seed }: ShownQuestion,
  sessionId: string,
  chatRef: RefObject<HTMLElement | null>,
  setReseeds: (next: (count: number) => number) => void,
): RefObject<{ text: string; files: string }> {
  const box = useRef({ text: '', files: '' })
  // biome-ignore lint/correctness/useExhaustiveDependencies: every new box starts with its seed.
  useLayoutEffect(() => {
    const { customAnswer = '', files }: AnswerDraft = seed
    box.current = { text: customAnswer, files: filesStamp(files) }
  }, [stamp, seed])
  useEffect(() => {
    if (questionId === null) return
    const onFocus = (event: FocusEvent) => {
      if (!isAnswerBox(event.target, chatRef.current)) return
      const { answers } = readDraft(draftKey(sessionId, questionId))
      const { customAnswer = '', files } = answers[index] ?? {}
      const same =
        customAnswer === box.current.text &&
        filesStamp(files) === box.current.files
      if (!same) setReseeds((count) => count + 1)
    }
    document.addEventListener('focusin', onFocus)
    return () => document.removeEventListener('focusin', onFocus)
  }, [questionId, index, sessionId, chatRef, setReseeds])
  return box
}

const isWritten = ({
  text,
  attachments,
}: ReturnType<ComposerQuestionsOptions['getMessage']>) =>
  Boolean(text?.trim() || attachments?.length)

/** Whether an unsent message waits for the question to be done. */
function useMessageKept(
  getMessage: ComposerQuestionsOptions['getMessage'],
  questionId: string | null,
  generation: number,
): boolean {
  const [kept, setKept] = useState(false)
  const read = useStableCallback(getMessage)
  // biome-ignore lint/correctness/useExhaustiveDependencies: whatever writes into the message meanwhile moves the generation.
  useLayoutEffect(() => {
    if (questionId === null) return
    setKept(isWritten(read()))
  }, [questionId, generation, read])
  return kept
}
