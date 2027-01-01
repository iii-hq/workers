import {
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { uid } from '@/hooks/use-conversations'
import {
  type DraftAttachmentChange,
  mergeSyncedAttachments,
  restoredDraftAttachment,
} from '@/lib/attachments/draft-attachments'
import {
  attachmentsFromFiles,
  foldersNotice,
  splitOversized,
} from '@/lib/attachments/from-files'
import { withOwnNames } from '@/lib/attachments/names'
import { chipsInOrder } from '@/lib/attachments/placement'
import {
  fileFor,
  hasPromptOffsets,
  promptClipboardEntries,
  promptClipboardPayload,
  readPromptClipboard,
  writePromptClipboard,
} from '@/lib/attachments/prompt-clipboard'
import {
  onComposerAttach,
  onComposerFocusRequest,
  onComposerInsert,
  registerComposer,
} from '@/lib/composer-insert'
import { errText } from '@/lib/errors'
import {
  keepUntilSaved,
  type StashedFile,
  type StashedPrompt,
  stashPrompt,
} from '@/lib/prompt-stash'
import type { Attachment } from '@/types/chat'
import {
  type HistoryNavResult,
  nextHistoryTarget,
  queuedTargetFor,
} from '../../queue-history'
import type { ComposerHost, ComposerSubmitPayload, SentPrompt } from '../host'
import { isInCodeBlock } from './code-position'
import type { DraftEditorHandle } from './DraftEditor'
import { type ChipPlacement, type SentDraft, tellDraftLoaded } from './draft'
import { filesLeftBehind, stepPrompt } from './prompt-history'

/** Pages that one ↑ looks through for a message of the person's. */
const MAX_PAGES = 8

/** Whether nothing of the message `was` is left at either end of `text`. */
function isAnother(text: string, was: string): boolean {
  return !text.includes(was.slice(0, 12)) && !text.includes(was.slice(-12))
}

async function stashedFile(
  { file, name, type, size, dataUrl, attachmentId, offset }: Attachment,
  sessionId: string | undefined,
): Promise<StashedFile> {
  const data =
    file ??
    (await fileFor({ name, type, size, dataUrl, attachmentId, sessionId }))
  if (!data) throw new Error(`${name} could not be read`)
  return { name, type, offset, data }
}

function withoutOffset({ offset, ...attachment }: Attachment): Attachment {
  void offset
  return attachment
}

const WAITS_FOR_FILES = 'This goes out as soon as its files are here.'
const STASH_WAITS_FOR_FILES =
  'This can be stashed as soon as the pasted files are here.'

/** A send that waits: what was written then. */
interface HeldSend {
  text: string
  /** The person's Enter; false for an insert that asked to be sent. */
  own: boolean
  /** How many texts of pages waited already: they go first. */
  behind?: number
}

/**
 * Everything about the draft but its looks: the files in it, the queued
 * message being edited, and when a send goes. The rules are the host's
 * (`composer/host`), and each protects something a person wrote.
 */
export function useDraftState(
  host: ComposerHost,
  editorRef: RefObject<DraftEditorHandle | null>,
  /** The send lock is closed: nothing written here goes out. */
  sendLocked: boolean,
) {
  const { chat, draft, send } = host
  const sendLockedRef = useRef(sendLocked)
  sendLockedRef.current = sendLocked
  // Handlers outlive the render that made them; they read the host here.
  const hostRef = useRef(host)
  useLayoutEffect(() => {
    hostRef.current = host
  })

  const [notice, setNotice] = useState<string | null>(null)
  const textRef = useRef(draft.initialText ?? '')
  const [hasText, setHasText] = useState(textRef.current.trim() !== '')
  // A file's place counts for opening the draft only: the text can change.
  const [files, setFiles] = useState<Attachment[]>(() =>
    (draft.initialAttachments ?? []).map(withoutOffset),
  )
  const filesRef = useRef(files)
  const show = useCallback((next: Attachment[]) => {
    filesRef.current = next
    setFiles(next)
  }, [])

  // The draft a send waits for: an Enter while the chat can't send yet, or an
  // answer with nowhere to go. Once it changes, it is the person's again.
  const waiting = useRef<HeldSend | null>(null)
  // The person's own send that waits, for the button to show it.
  const [waits, setWaits] = useState(false)
  const setWaiting = useCallback((next: HeldSend | null) => {
    waiting.current = next
    setWaits(next?.own === true)
  }, [])

  // The queued message in the editor; `null` = the person's own draft.
  const browsedRef = useRef<string | null>(null)
  // The sent message in the box; the person's own again once they change it.
  const recalled = useRef<SentPrompt | null>(null)
  // ↑ for a message that isn't loaded yet: how many pages it may still take.
  const pagesLeft = useRef(0)
  // Each browse is numbered, so a late answer never settles a newer one.
  const browseCount = useRef(0)
  const browse = useCallback(
    (id: string | null) => {
      browseCount.current += 1
      browsedRef.current = id
      setWaiting(null)
      hostRef.current.onBrowseQueued(id)
    },
    [setWaiting],
  )

  const reportFiles = useCallback(
    (next: Attachment[], change: DraftAttachmentChange) => {
      show(next)
      setWaiting(null)
      if (browsedRef.current === null) {
        hostRef.current.draft.onAttachmentsChange(next, change)
      }
    },
    [setWaiting, show],
  )

  const blocked = chat.blocked || (send.streaming && !send.queueWhileStreaming)
  const canSend = !blocked && !send.submitBlocked
  const ready = canSend && host.models.selected !== null
  const readyRef = useRef(ready)
  readyRef.current = ready
  const canSendRef = useRef(canSend)
  canSendRef.current = canSend

  const clear = useCallback(() => {
    textRef.current = ''
    setHasText(false)
    editorRef.current?.load('')
  }, [editorRef])

  // How many pastes and drops still have files on their way, and the draft whose
  // send waits for them: without them it would be another message.
  const arriving = useRef(0)
  const waitsForFiles = useRef<string | null>(null)
  // The send came while an input method was writing a word: finishing that word
  // changes the draft, and is no change of mind.
  const sentInWord = useRef(false)
  // The draft is another box's once this one is gone, and the send is off.
  useLayoutEffect(
    () => () => {
      const waited = waiting.current?.own || waitsForFiles.current !== null
      // Of an edited message of the queue `onAbandon` says it (below).
      if (waited && browsedRef.current === null) {
        hostRef.current.send.onHeldDropped?.('replaced')
      }
      // Its files can still arrive.
      waiting.current = null
      waitsForFiles.current = null
    },
    [],
  )

  // Closing the send lock takes back a send that waits, also one that was
  // decided before the chat opened. An answer is not locked: one that waits in
  // the box goes on waiting beside it.
  useEffect(() => {
    if (!sendLocked) return
    const held = waiting.current
    setWaiting(null)
    if (held && !held.own) {
      hostRef.current.send.heldSends.current.unshift(held.text)
      clear()
      hostRef.current.draft.onTextChange('')
    }
    hostRef.current.send.claimDraftSend()
    if (waitsForFiles.current === null) return
    waitsForFiles.current = null
    setNotice(null)
  }, [sendLocked, clear, setWaiting])

  const read = useCallback((): ComposerSubmitPayload => {
    // An unchanged draft keeps its own spelling, unless files sit in it:
    // their places are measured in the document's.
    const sent: SentDraft | undefined =
      filesRef.current.length > 0 ? editorRef.current?.read() : undefined
    const written = sent?.text ?? textRef.current
    const text = written.trim()
    const lead = written.length - written.trimStart().length
    const places = new Map(sent?.chips.map((c) => [c.id, c.offset]))
    const inOrder = chipsInOrder(filesRef.current, [...places.keys()])
    return {
      text,
      attachments: inOrder.map((file) => {
        const at = places.get(file.id)
        return at === undefined || text === ''
          ? file
          : { ...file, offset: Math.min(Math.max(at - lead, 0), text.length) }
      }),
    }
  }, [editorRef])

  const submit = useCallback(
    (beforeSend?: () => void) => {
      if (sendLockedRef.current) return
      const { send: now, queue } = hostRef.current
      const payload = read()
      const empty = payload.text === '' && payload.attachments.length === 0
      const browsed = browsedRef.current
      // First its files, then the chat: with one of them missing it would be
      // another message.
      if (arriving.current > 0 && (canSendRef.current || now.holdSubmit)) {
        // One wait at a time: an earlier one would outlive a file that is gone.
        setWaiting(null)
        waitsForFiles.current = textRef.current
        sentInWord.current =
          editorRef.current?.editor()?.view.composing ?? false
        setNotice(WAITS_FOR_FILES)
        return
      }
      if (!canSendRef.current) {
        if (now.holdSubmit && (browsed !== null || !empty)) {
          setWaiting({
            text: textRef.current,
            own: true,
            behind: now.heldSends.current.length,
          })
        }
        return
      }
      setWaiting(null)
      pagesLeft.current = 0
      if (browsed !== null) {
        queue?.onEdit(browsed, empty ? null : payload)
        browse(null)
      } else {
        if (empty) return
        beforeSend?.()
        now.submit(payload)
        if (recalled.current) setNotice(null)
        recalled.current = null
      }
      clear()
      hostRef.current.draft.onTextChange('')
      // `remove` would delete the files the message now carries.
      reportFiles([], { reason: browsed === null ? 'submit' : 'edit' })
    },
    [browse, clear, editorRef, read, reportFiles, setWaiting],
  )

  // The queued message as it was put into the editor.
  const loaded = useRef<ComposerSubmitPayload | null>(null)
  /** Back to an empty draft of the person's own. The message went to the agent;
   *  an edit whose Enter waits is the host's to keep, as if it had gone. */
  const drop = useCallback(() => {
    const id = browsedRef.current
    const edit = read()
    const from = loaded.current
    const files = filesRef.current
    const changed =
      edit.text !== from?.text.trim() ||
      files.length !== from.attachments.length ||
      files.some((file, i) => file.id !== from.attachments[i].id)
    const sends = waiting.current?.own || waitsForFiles.current !== null
    if (id !== null && changed && sends) {
      const empty = edit.text === '' && edit.attachments.length === 0
      hostRef.current.queue?.onEdit(id, empty ? null : edit)
    }
    browse(null)
    show([])
    clear()
    // What was to go out with the files is gone; they must not go alone.
    if (waitsForFiles.current !== null) setNotice(null)
    waitsForFiles.current = null
  }, [browse, clear, read, show])

  // Before the effect below, which would say that the edit is still here.
  const queued = host.queue?.messages
  useEffect(() => {
    const id = browsedRef.current
    if (id !== null && !queued?.some((message) => message.id === id)) drop()
  }, [queued, drop])

  // Before the effects that send: a send that is off must not go out in the
  // same moment the chat can send again.
  const { dropHeld, holdSubmit, onHeldDropped } = send
  const dropped = useRef(dropHeld)
  useEffect(() => {
    const failed = dropped.current !== dropHeld
    dropped.current = dropHeld
    if (!waiting.current?.own && waitsForFiles.current === null) return
    if (!failed && (canSend || holdSubmit)) return
    setWaiting(null)
    if (waitsForFiles.current !== null) setNotice(null)
    waitsForFiles.current = null
    onHeldDropped?.(failed ? 'failed' : 'blocked')
  }, [dropHeld, canSend, holdSubmit, onHeldDropped, setWaiting])
  // A Stop is for a send that still waits for its file, too. One that is
  // pressed after it may wait.
  const { stopping } = send
  useEffect(() => {
    if (!stopping || waitsForFiles.current === null) return
    waitsForFiles.current = null
    setNotice(null)
  }, [stopping])
  // Without a model the person's own goes too: the chat says what is missing,
  // as for any Enter then.
  useEffect(() => {
    if (canSend && !ready && waiting.current?.own) submit()
  }, [canSend, ready, submit])
  // What waited goes once the composer can send and has a model.
  useEffect(() => {
    if (!ready) return
    const { claimDraftSend, heldSends } = hostRef.current.send
    // Asking uses the claim up, so only now, and also when it is not needed:
    // left over, it would send the next composer's draft.
    const claimed = claimDraftSend()
    const held = waiting.current
    const beside = heldSends.current.splice(0)
    const sendBeside = (texts: readonly string[]) => {
      for (const text of texts) {
        hostRef.current.send.submit({ text, attachments: [] })
      }
    }
    sendBeside(beside.splice(0, held?.behind ?? 0))
    const decided = held?.text ?? claimed
    // The person's own can be files alone, or a queued message emptied.
    if (held?.own || (decided?.trim() && decided === textRef.current)) submit()
    sendBeside(beside)
  }, [ready, submit])

  /** The person changed the draft in the editor. */
  const onEditorChange = useCallback(
    (text: string, ids: string[]) => {
      // When only a file went, the words stay unsaid: another view of the chat
      // can have newer ones.
      const isNewText = text !== textRef.current
      textRef.current = text
      setHasText(text.trim() !== '')
      pagesLeft.current = 0
      if (recalled.current && isAnother(text, recalled.current.text)) {
        recalled.current = null
        setNotice(null)
      }
      if (waiting.current?.text !== text) setWaiting(null)
      if (waitsForFiles.current !== null && waitsForFiles.current !== text) {
        waitsForFiles.current = sentInWord.current ? text : null
        if (!sentInWord.current) setNotice(null)
      }
      if (browsedRef.current === null && isNewText) {
        hostRef.current.draft.onTextChange(text)
      }
      const present = new Set(ids)
      const kept = filesRef.current.filter((file) => present.has(file.id))
      const gone = filesRef.current.filter((file) => !present.has(file.id))
      if (gone.length > 0 && waitsForFiles.current !== null) {
        waitsForFiles.current = null
        setNotice(null)
      }
      for (const file of gone) deleted.current.set(file.id, file)
      if (gone.length > 0) reportFiles(kept, { reason: 'remove' })
      const known = new Set(kept.map((file) => file.id))
      const back = ids.flatMap((id) => {
        const file = known.has(id) ? undefined : deleted.current.get(id)
        deleted.current.delete(id)
        return file ? [file] : []
      })
      if (back.length > 0) {
        // A queued message's files are not released: they keep their copies.
        const files =
          browsedRef.current === null ? back.map(restoredDraftAttachment) : back
        reportFiles([...kept, ...withOwnNames(files, kept)], {
          reason: 'attach',
        })
      }
    },
    [reportFiles, setWaiting],
  )
  // Files whose chip was deleted, for an undo to bring back with their bytes.
  const deleted = useRef(new Map<string, Attachment>())

  // The places are used up; saved with the draft they would soon be wrong.
  useEffect(() => {
    const { initialAttachments, onAttachmentsChange } = hostRef.current.draft
    if (initialAttachments?.some((file) => file.offset !== undefined)) {
      onAttachmentsChange(filesRef.current, { reason: 'hydrate' })
    }
  }, [])

  // Ids, bytes and thumbnails the host learned since.
  const { syncedAttachments } = draft
  useEffect(() => {
    if (!syncedAttachments) return
    const next = mergeSyncedAttachments(filesRef.current, syncedAttachments)
    if (next !== filesRef.current) show(next)
  }, [syncedAttachments, show])

  /** False when one was too big and stayed out; the notice says so. */
  const attach = useCallback(
    (picked: Attachment[], placement: ChipPlacement = 'caret') => {
      if (picked.length === 0) return true
      const { fit, notice: tooBig } = splitOversized(picked)
      setNotice(tooBig)
      if (fit.length === 0) return false
      // In the list first: a chip the list doesn't know is not drawn.
      const next = withOwnNames(fit, filesRef.current)
      reportFiles([...filesRef.current, ...next], { reason: 'attach' })
      editorRef.current?.insertChips(
        next.map((file) => file.id),
        placement,
      )
      return tooBig === null
    },
    [editorRef, reportFiles],
  )

  /** Take files in once they are here (`null` = gone). */
  const receive = useCallback(
    async <T>(
      files: Promise<ReadonlyArray<T | null>>,
      take: (found: ReadonlyArray<T | null>) => boolean | void,
    ) => {
      arriving.current += 1
      const found = await files.catch(() => null)
      try {
        // Put into a word an input method is writing, they would double it.
        // The limit is for Android, which can keep a word open while idle.
        await editorRef.current?.waitForComposition(AbortSignal.timeout(10_000))
      } catch {
        // Without the wait the word may break, but the files are not lost.
      }
      sentInWord.current = false
      arriving.current -= 1
      // The files change the draft themselves; only the person's own changes
      // take the send back.
      const sends = waitsForFiles.current !== null
      const whole = take(found ?? []) !== false
      waitsForFiles.current = null
      const gone = found === null || found.includes(null)
      // Neither does a send go without them that was held for the chat before.
      if ((gone || !whole) && waiting.current?.own) setWaiting(null)
      if (!whole) return
      if (gone) {
        setNotice('A file is gone. Attach it again, or send without it.')
      } else if (sends && arriving.current > 0) {
        waitsForFiles.current = textRef.current
        setNotice(WAITS_FOR_FILES)
      } else if (sends) {
        setNotice(null)
        submitRef.current()
      } else if (arriving.current === 0) {
        setNotice((now) => (now === STASH_WAITS_FOR_FILES ? null : now))
      }
    },
    [editorRef, setWaiting],
  )
  const submitRef = useRef(submit)
  submitRef.current = submit

  // Read at once, but put in one after the other, in the order they were added.
  const lastAttach = useRef(Promise.resolve())
  const attachFiles = useCallback(
    (picked: File[], folders: readonly string[] = []): Promise<void> => {
      const left = foldersNotice(folders)
      if (picked.length === 0) {
        if (left === null) return Promise.resolve()
        // In turn as well, or the files before it would take its notice away.
        const say = () => setNotice(left)
        lastAttach.current = lastAttach.current.then(say, say)
        return lastAttach.current
      }
      const read = attachmentsFromFiles(picked).catch(() => [null])
      const inTurn = lastAttach.current.then(
        () => read,
        () => read,
      )
      lastAttach.current = receive<Attachment>(inTurn, (found) => {
        const whole = attach(found.filter((file) => file !== null))
        if (left === null) return whole
        // Behind what the attach says about files that are too big.
        setNotice((said) => (whole || said === null ? left : `${said} ${left}`))
        return false
      })
      return lastAttach.current
    },
    [attach, receive],
  )

  // A copied prompt brings its files along (`prompt-clipboard`).
  const onCopy = useCallback(
    (event: ClipboardEvent, chips: SentDraft['chips']) => {
      const at = new Map(chips.map((chip) => [chip.id, chip.offset]))
      const payload = promptClipboardPayload(
        filesRef.current.flatMap((file) => {
          const offset = at.get(file.id)
          return offset === undefined
            ? []
            : [{ ...withoutOffset(file), offset }]
        }),
        hostRef.current.chat.sessionId,
      )
      if (payload && event.clipboardData) {
        writePromptClipboard(event.clipboardData, payload)
      }
    },
    [],
  )
  const onPaste = useCallback(
    (event: ClipboardEvent): boolean => {
      const payload = readPromptClipboard(event.clipboardData)
      const editor = editorRef.current
      if (!payload || !editor) return false
      const words = event.clipboardData?.getData('text/plain') ?? ''
      const state = editor.editor()?.state
      const inCode = state !== undefined && isInCodeBlock(state)
      if (!words || inCode || !hasPromptOffsets(payload)) {
        // Into an empty draft the chips lead, as above the message they are from.
        const blank =
          textRef.current.trim() === '' && filesRef.current.length === 0
        void receive(promptClipboardEntries(payload), (found) =>
          attach(
            found.filter((file) => file !== null),
            blank ? 'start' : 'caret',
          ),
        )
        // Chips alone carry no words; else the words paste as any text.
        return !words
      }
      const ids = payload.attachments.map(() => uid())
      editor.insertText(
        words,
        payload.attachments.map(({ offset }, i) => ({ id: ids[i], offset })),
      )
      // The chips show once their files are back.
      void receive(promptClipboardEntries(payload), (found) => {
        editor.removeChips(new Set(ids.filter((_, i) => !found[i])))
        // Only into the draft they were pasted in: by now it can be sent, or
        // another one be open. A chip deleted meanwhile keeps its file for an
        // undo.
        const present = new Set(editor.read().chips.map((chip) => chip.id))
        const back: Attachment[] = []
        found.forEach((file, i) => {
          if (!file) return
          const pasted = { ...file, id: ids[i] }
          if (present.has(pasted.id)) back.push(pasted)
          else deleted.current.set(pasted.id, pasted)
        })
        if (back.length > 0) {
          const here = filesRef.current
          reportFiles([...here, ...withOwnNames(back, here)], {
            reason: 'attach',
          })
        }
      })
      return true
    },
    [attach, editorRef, receive, reportFiles],
  )

  const load = useCallback(
    (result: HistoryNavResult): boolean => {
      // Files on their way belong to the draft they were pasted in.
      if (result.kind === 'noop' || arriving.current > 0) return false
      const { target } = result
      const previous = browsedRef.current
      if (previous !== null && previous !== target.id) {
        hostRef.current.queue?.onRelease(previous)
      }
      recalled.current = null
      pagesLeft.current = 0
      browse(target.id)
      loaded.current = target
      const count = browseCount.current
      show(target.attachments.map(withoutOffset))
      textRef.current = target.text
      setHasText(target.text.trim() !== '')
      editorRef.current?.load(target.text, target.attachments)
      if (target.id !== null) {
        void hostRef.current.queue?.onReserve(target.id).then((reserved) => {
          if (reserved || browseCount.current !== count) return
          // It already went to the agent: a copy would send it twice.
          drop()
        })
      }
      return true
    },
    [browse, drop, editorRef, show],
  )
  const recall = useCallback(
    (direction: 'up' | 'down'): boolean => {
      const { sent, draft: own } = hostRef.current
      const editor = editorRef.current
      // Files here, or on their way, make it a draft of the person's own.
      if (!sent || filesRef.current.length > 0 || arriving.current > 0) {
        return false
      }
      const at =
        recalled.current?.text === textRef.current ? recalled.current : null
      if (at ? !editor?.isAtEdge(direction) : textRef.current !== '') {
        return false
      }
      const next = stepPrompt(sent.prompts(), at, direction)
      if (next === undefined) {
        if (direction === 'down' || !sent.loadEarlier) return false
        pagesLeft.current = MAX_PAGES
        sent.loadEarlier()
        return true
      }
      recalled.current = next
      setWaiting(null)
      pagesLeft.current = 0
      const text = next?.text ?? ''
      textRef.current = text
      setHasText(text !== '')
      editor?.replace(text)
      own.onTextChange(text)
      setNotice(next ? filesLeftBehind(next.files) : null)
      return true
    },
    [editorRef, setWaiting],
  )

  const history = useCallback(
    (direction: 'up' | 'down') => {
      const { queue, sent } = hostRef.current
      const queued = queue?.messages ?? []
      if (recalled.current?.text === textRef.current) return recall(direction)
      // What waits comes first: it is taken out of the queue, and one that
      // was sent is only copied, so one key must not mix them.
      if (queued.length > 0 || browsedRef.current !== null) {
        return load(
          nextHistoryTarget(
            queued,
            browsedRef.current,
            textRef.current,
            direction,
            filesRef.current,
          ),
        )
      }
      return sent?.waits ? false : recall(direction)
    },
    [load, recall],
  )

  // The page that ↑ asked for is here. Whatever the person does meanwhile
  // takes the wish back.
  const loadingEarlier = host.sent?.loadingEarlier
  useEffect(() => {
    if (loadingEarlier || pagesLeft.current === 0) return
    const { sent } = hostRef.current
    const left = pagesLeft.current - 1
    pagesLeft.current = 0
    if (!sent || sent.earlierFailed || !editorRef.current?.hasFocus()) return
    history('up')
    // An agent's long turn can fill a page alone.
    if (pagesLeft.current > 0) pagesLeft.current = left
  }, [loadingEarlier, editorRef, history])

  // The queue's Edit. A request already here on mount was answered before.
  const { editQueuedRequest } = host
  const answered = useRef(editQueuedRequest?.nonce)
  useEffect(() => {
    if (!editQueuedRequest || answered.current === editQueuedRequest.nonce) {
      return
    }
    answered.current = editQueuedRequest.nonce
    const request = editQueuedRequest
    // After this commit: the editor draws the message's chips at once.
    queueMicrotask(() => {
      load(
        queuedTargetFor(
          hostRef.current.queue?.messages ?? [],
          browsedRef.current,
          textRef.current,
          request.id,
          filesRef.current,
        ),
      )
      editorRef.current?.focus()
    })
  }, [editQueuedRequest, editorRef, load])

  // Going away mid-edit: this is the only copy, so the host keeps it.
  useEffect(
    () => () => {
      const id = browsedRef.current
      if (id === null) return
      hostRef.current.queue?.onAbandon(id, {
        text: textRef.current.trim(),
        attachments: filesRef.current,
      })
    },
    [],
  )

  // The insert bus: IDE, browser, voice, question cards and worker pages.
  const { composerId, externalInput, sessionId } = chat
  useEffect(() => {
    if (!externalInput) return
    // A page hands a longer text over line by line. Written as one, its blank
    // lines and code blocks stay what they are.
    let lines: string[] = []
    let stay = true
    const write = () => {
      if (lines.length === 0) return
      editorRef.current?.append(lines.join('\n'), false, stay)
      if (!stay) editorRef.current?.focus()
      lines = []
      stay = true
    }
    const off = [
      registerComposer(composerId, sessionId),
      onComposerAttach((picked) => void attachFiles(picked), composerId),
      onComposerFocusRequest(
        ({ atEnd }) => editorRef.current?.focus(atEnd),
        composerId,
      ),
      onComposerInsert(({ text, inline, submit: sends, focus }) => {
        if (!sends) {
          if (inline) {
            write()
            editorRef.current?.append(text, true)
            if (focus !== false) editorRef.current?.focus()
            return
          }
          if (lines.length === 0) queueMicrotask(write)
          lines.push(text)
          if (focus !== false) stay = false
          return
        }
        write()
        // An answer goes out on its own, past the editor: it is nobody's
        // draft. Until the chat can send, it waits where the person sees it
        // if nothing is written there, else beside what is. The send lock
        // holds what is in the editor, and an answer is not locked.
        const { send: now, draft: seed } = hostRef.current
        if (readyRef.current) {
          now.submit({ text, attachments: [] })
        } else if (
          now.insertsWait ||
          now.heldSends.current.length > 0 ||
          sendLockedRef.current ||
          browsedRef.current !== null ||
          textRef.current.trim() !== '' ||
          filesRef.current.length > 0 ||
          arriving.current > 0
        ) {
          now.heldSends.current.push(text)
        } else {
          editorRef.current?.load(text)
          textRef.current = text
          setHasText(true)
          seed.onTextChange(text)
          setWaiting({ text, own: false })
        }
      }, composerId),
    ]
    return () => {
      write()
      for (const stop of off) stop()
    }
  }, [attachFiles, composerId, editorRef, externalInput, sessionId, setWaiting])

  const stash = useCallback(async () => {
    if (browsedRef.current !== null) {
      setNotice(
        "A message from the queue can't be stashed. Take it out of the queue first.",
      )
      return
    }
    if (arriving.current > 0) {
      // Whoever puts it aside doesn't want it sent any more.
      waitsForFiles.current = null
      if (waiting.current?.own) setWaiting(null)
      setNotice(STASH_WAITS_FOR_FILES)
      return
    }
    const inner = editorRef.current?.editor()
    const words = textRef.current
    const ids = filesRef.current.map(({ id }) => id).join()
    const { text, attachments } = read()
    if (!text && attachments.length === 0) return
    // Before it is stored: a send that waits would go out meanwhile.
    setWaiting(null)
    try {
      await stashPrompt(
        text,
        // The bytes come along: the chat's own copies go with its draft.
        await Promise.all(
          attachments.map((file) =>
            stashedFile(file, hostRef.current.chat.sessionId),
          ),
        ),
      )
    } catch (err) {
      setNotice(`Not stashed: ${errText(err)}`)
      return
    }
    // Written on meanwhile, here or, with this composer gone, anywhere: then it
    // is in both, never in neither.
    const same =
      Boolean(inner) &&
      editorRef.current?.editor() === inner &&
      textRef.current === words &&
      filesRef.current.map(({ id }) => id).join() === ids
    if (!same) return
    recalled.current = null
    setNotice(null)
    clear()
    hostRef.current.draft.onTextChange('')
    reportFiles([], { reason: 'remove' })
  }, [editorRef, clear, read, reportFiles, setWaiting])

  const unstash = useCallback(
    async ({ id, text, files: stashed }: StashedPrompt) => {
      const read = await Promise.all(
        stashed.map(async ({ name, type, data, offset }) => {
          const file = new File([data], name, { type })
          const [attachment] = await attachmentsFromFiles([file])
          return { ...attachment, offset }
        }),
      )
      const editor = editorRef.current
      const inner = editor?.editor()
      if (!editor || !inner) return false
      if (browsedRef.current !== null) {
        setNotice('First finish the message from the queue that is in the box.')
        return false
      }
      const back = withOwnNames(read, filesRef.current)
      // In the list first: a chip the list doesn't know is not drawn.
      reportFiles([...filesRef.current, ...back.map(withoutOffset)], {
        reason: 'attach',
      })
      if (text) {
        editor.append(
          text,
          false,
          false,
          back.map(({ id, offset }) => ({ id, offset })),
        )
      } else {
        editor.insertChips(
          back.map(({ id }) => id),
          'end',
        )
      }
      // A command at its end opens no menu, which would take the next Enter.
      tellDraftLoaded(inner)
      // Only now, and the words once more: what was saved while they went in
      // was not all of them.
      const { chat, draft } = hostRef.current
      keepUntilSaved(chat.sessionId ?? chat.composerId, id)
      if (text) draft.onTextChange(textRef.current)
      editor.focus()
      return true
    },
    [editorRef, reportFiles],
  )

  return {
    stash,
    unstash,
    say: setNotice,
    files,
    hasContent: hasText || files.length > 0,
    blocked,
    canSend,
    waits,
    notice,
    dismissNotice: () => setNotice(null),
    submit,
    attach,
    attachFiles,
    history,
    onEditorChange,
    onPaste,
    onCopy,
  }
}
