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
  type DraftPlaces,
  mergeSyncedAttachments,
  placedChips,
  placesOf,
  restoredDraftAttachment,
  withoutPlace,
} from '@/lib/attachments/draft-attachments'
import {
  attachmentsFromFiles,
  foldersNotice,
  splitOversized,
} from '@/lib/attachments/from-files'
import { withOwnNames } from '@/lib/attachments/names'
import { chipsInOrder } from '@/lib/attachments/placement'
import {
  hasPromptOffsets,
  promptClipboardEntries,
  promptClipboardPayload,
  readPromptClipboard,
  writePromptClipboard,
} from '@/lib/attachments/prompt-clipboard'
import {
  claimHeldFiles,
  onComposerAttach,
  onComposerFocusRequest,
  onComposerInsert,
  registerComposer,
} from '@/lib/composer-insert'
import type { SendTo } from '@/lib/send-key'
import type { Attachment } from '@/types/chat'
import {
  type HistoryNavResult,
  nextHistoryTarget,
  queuedTargetFor,
} from '../../queue-history'
import type { ComposerHost, ComposerSubmitPayload } from '../host'
import { isInCodeBlock } from './code-position'
import type { DraftEditorHandle } from './DraftEditor'
import type { ChipPlacement, SentDraft } from './draft'

const WAITS_FOR_FILES = 'This goes out as soon as its files are here.'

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
  shellRef: RefObject<HTMLElement | null>,
) {
  const { chat, draft, send } = host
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
    (draft.initialAttachments ?? []).map(withoutPlace),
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
  // Where what waits, for either reason, leads once it goes.
  const waitsTo = useRef<SendTo>('here')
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
    (
      beforeSend?: () => void,
      to: SendTo = 'here',
      /** Told of the person's own message, also when it has to wait. */
      byHand?: (sent: { text: string; withFiles: boolean }) => void,
    ) => {
      const { send: now, queue } = hostRef.current
      const payload = read()
      const empty = payload.text === '' && payload.attachments.length === 0
      const browsed = browsedRef.current
      if (to === 'new' && browsed !== null) return
      waitsTo.current = to
      const tell = () => {
        if (browsed !== null || payload.text === '') return
        const withFiles = payload.attachments.length > 0 || arriving.current > 0
        byHand?.({ text: payload.text, withFiles })
      }
      // First its files, then the chat: with one of them missing it would be
      // another message.
      if (arriving.current > 0 && (canSendRef.current || now.holdSubmit)) {
        tell()
        // One wait at a time: an earlier one would outlive a file that is gone.
        setWaiting(null)
        waitsForFiles.current = textRef.current
        sentInWord.current =
          editorRef.current?.editor()?.view.composing ?? false
        setNotice(WAITS_FOR_FILES)
        now.onHeld?.()
        return
      }
      if (!canSendRef.current) {
        if (now.holdSubmit && (browsed !== null || !empty)) {
          tell()
          setWaiting({
            text: textRef.current,
            own: true,
            behind: now.heldSends.current.length,
          })
          now.onHeld?.()
        }
        return
      }
      setWaiting(null)
      if (browsed !== null) {
        queue?.onEdit(browsed, empty ? null : payload)
        browse(null)
      } else {
        if (empty) return
        tell()
        beforeSend?.()
        // The box is emptied below, so it goes out one way or the other.
        if (to !== 'here' && now.submitInBackground) {
          now.submitInBackground(payload, to)
        } else {
          now.submit(payload)
        }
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
    if (canSend && !ready && waiting.current?.own) {
      submit(undefined, waitsTo.current)
    }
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
    if (held?.own || (decided?.trim() && decided === textRef.current)) {
      submit(undefined, held?.own === true ? waitsTo.current : 'here')
    }
    sendBeside(beside)
  }, [ready, submit])

  // Where the chips stand in `textRef`: the editor is gone when it is asked.
  const placesRef = useRef<DraftPlaces | undefined>(undefined)
  /** The person changed the draft in the editor. */
  const onEditorChange = useCallback(
    (
      text: string,
      ids: string[],
      places: DraftPlaces | undefined,
      hasMoved: boolean,
    ) => {
      // When only a file went, the words stay unsaid: another view of the chat
      // can have newer ones.
      const isNewDraft = text !== textRef.current || hasMoved
      textRef.current = text
      placesRef.current = places
      setHasText(text.trim() !== '')
      if (waiting.current?.text !== text) setWaiting(null)
      if (waitsForFiles.current !== null && waitsForFiles.current !== text) {
        waitsForFiles.current = sentInWord.current ? text : null
        if (!sentInWord.current) setNotice(null)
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
      // After the files: a place counts for one the draft has.
      if (browsedRef.current === null && isNewDraft) {
        hostRef.current.draft.onTextChange(text, places)
      }
    },
    [reportFiles, setWaiting],
  )
  // Files whose chip was deleted, for an undo to bring back with their bytes.
  const deleted = useRef(new Map<string, Attachment>())

  // The places were for this mount only: the text can change from here on.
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
        submitRef.current(undefined, waitsTo.current)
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
          return offset === undefined ? [] : [{ ...withoutPlace(file), offset }]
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
      browse(target.id)
      loaded.current = target
      const count = browseCount.current
      show(target.attachments.map(withoutPlace))
      textRef.current = target.text
      placesRef.current = placesOf(target.attachments)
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
  const placedFiles = useCallback(
    () => placedChips(filesRef.current, placesRef.current ?? new Map()),
    [],
  )
  const history = useCallback(
    (direction: 'up' | 'down') =>
      load(
        nextHistoryTarget(
          hostRef.current.queue?.messages ?? [],
          browsedRef.current,
          textRef.current,
          direction,
          placedFiles(),
        ),
      ),
    [load, placedFiles],
  )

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
          placedFiles(),
        ),
      )
      editorRef.current?.focus()
    })
  }, [editQueuedRequest, editorRef, load, placedFiles])

  // Going away mid-edit: this is the only copy, so the host keeps it.
  useEffect(
    () => () => {
      const id = browsedRef.current
      if (id === null) return
      const text = textRef.current
      const lead = text.length - text.trimStart().length
      hostRef.current.queue?.onAbandon(id, {
        text: text.trim(),
        attachments: placedFiles().map((file) =>
          file.offset === undefined
            ? file
            : { ...file, offset: Math.max(file.offset - lead, 0) },
        ),
      })
    },
    [placedFiles],
  )

  // The insert bus: IDE, browser, voice, question cards and worker pages.
  const { composerId, externalInput, sessionId } = chat
  // Mounted, but in a tab behind another: `inert` keeps it out of reach.
  const isHidden = useCallback(
    () => Boolean(shellRef.current?.closest('[inert]')),
    [shellRef],
  )
  // Files dropped on the chat's row in the list, before the chat was open. Not
  // for one nobody sees: the chat is opening somewhere else for them.
  useEffect(() => {
    if (externalInput && sessionId && !isHidden())
      void attachFiles(claimHeldFiles(sessionId))
  }, [attachFiles, externalInput, sessionId, isHidden])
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
      registerComposer(composerId, sessionId, isHidden),
      onComposerAttach((picked) => void attachFiles(picked), composerId),
      onComposerFocusRequest(() => editorRef.current?.focus(), composerId),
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
        // if nothing is written there, else beside what is.
        const { send: now, draft: seed } = hostRef.current
        if (readyRef.current) {
          now.submit({ text, attachments: [] })
        } else if (
          now.insertsWait ||
          now.heldSends.current.length > 0 ||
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
          waitsTo.current = 'here'
        }
      }, composerId),
    ]
    return () => {
      write()
      for (const stop of off) stop()
    }
  }, [
    attachFiles,
    composerId,
    editorRef,
    externalInput,
    isHidden,
    sessionId,
    setWaiting,
  ])

  const mention = useCallback(
    (token: string) => editorRef.current?.mention(token),
    [editorRef],
  )

  return {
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
    mention,
    history,
    onEditorChange,
    onPaste,
    onCopy,
  }
}
