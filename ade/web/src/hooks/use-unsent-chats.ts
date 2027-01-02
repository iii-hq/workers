/**
 * The unsent chats of the conversation store: kept while they are written,
 * followed when another tab changes them, handed to their session once they
 * have one, and discarded with a way back. The records are `unsent-chats.ts`,
 * the bytes of their files `unsent-files.ts`.
 */
import {
  type Dispatch,
  type RefObject,
  type SetStateAction,
  useCallback,
  useEffect,
  useRef,
  useState,
} from 'react'
import type { DraftAttachmentStore } from '@/lib/attachments/draft-attachments'
import { nameFamily, nameKept } from '@/lib/attachments/stored-name'
import {
  restoreChatDraftSeed,
  retireChatDraftSeed,
} from '@/lib/chat-draft-seeds'
import { isChatStarting } from '@/lib/chat-start'
import { claimDraftSend } from '@/lib/composer-insert'
import { GOING_MS, isGoingElsewhere, tellGoingEnded } from '@/lib/going-chats'
import {
  heldMessages,
  isReturned,
  keepReturned,
  releaseMessage,
} from '@/lib/held-message'
import { publishLiveDraft, replaceLiveDraft } from '@/lib/live-drafts'
import {
  forgetLegacyUnsentText,
  forgetUnsentChat,
  hearUnsentChat,
  isHeard,
  isOnlyInTab,
  isRemembered,
  isUnsent,
  keepChoices,
  keepWritten,
  loadUnsentChat,
  subscribeUnsentChats,
  unsentChatIds,
  unsentChatOf,
  unsentConversation,
  unsentText,
} from '@/lib/unsent-chats'
import {
  forgetUnsentFiles,
  isNameOnly,
  keepUnsentFiles,
  loadUnsentFiles,
  markKept,
  sweepUnsentFiles,
  withBytes,
} from '@/lib/unsent-files'
import type { Attachment, Conversation } from '@/types/chat'

/** Another tab's keystrokes arrive one by one; the list follows in steps. */
const FOLLOW_MS = 250
/** A tab that sent a chat has cleared its record long before this. */
const SETTLE_MS = 1_500
/** A draft the session would not take is offered to it again after this. */
const HAND_AGAIN_MS = 30_000

type IsCopy = (chip: Attachment, stored: Attachment) => boolean

const isSureCopy: IsCopy = (chip, a) =>
  a.id === chip.id ||
  (!!chip.attachmentId && a.attachmentId === chip.attachmentId)

const isCopyNamed =
  (kept: ReturnType<typeof nameKept>): IsCopy =>
  (chip, a) =>
    a.size === chip.size && nameKept(chip.name, a.name) === kept

/** The chips of this tab with the copies the session has of them, after what
 *  only the session has. A stored copy goes by another id, and a chip that was
 *  never told of it has only its name and size to go by. */
function withStored(chips: Attachment[], stored: readonly Attachment[]) {
  const left = [...stored]
  const copies = new Map<Attachment, Attachment>()
  const match = (some: Attachment[], isCopy: IsCopy) => {
    for (const chip of some) {
      if (copies.has(chip)) continue
      const at = left.findIndex((a) => isCopy(chip, a))
      if (at >= 0) copies.set(chip, left.splice(at, 1)[0])
    }
  }
  // First, so that no other chip claims a sure copy by its name.
  match(chips, isSureCopy)
  const untold = chips.filter((c) => !copies.has(c) && !c.attachmentId)
  // With fewer copies than chips of one name, one of them was never stored.
  // Which one, nobody knows, and the bytes of a chip with a copy are let go of.
  const allStored = untold.filter((chip) => {
    const isTwin = (a: Attachment) =>
      a.size === chip.size && nameFamily(a.name) === nameFamily(chip.name)
    return untold.filter(isTwin).length <= left.filter(isTwin).length
  })
  match(allStored, isCopyNamed('same'))
  match(allStored, isCopyNamed('numbered'))
  const known = chips.map((chip) => {
    const copy = copies.get(chip)
    if (!copy) return chip
    return { ...chip, attachmentId: copy.attachmentId, name: copy.name }
  })
  return [...left, ...known]
}

const notReadBack = (names: readonly string[]) =>
  `${names.join(', ')} could not be read back. Attach ${names.length === 1 ? 'it' : 'them'} again.`

interface UnsentChatsHost {
  conversations: Conversation[]
  conversationsRef: RefObject<Conversation[]>
  setConversations: Dispatch<SetStateAction<Conversation[]>>
  draftTextsRef: RefObject<Map<string, string>>
  /** Its chips come and go with their places in the words of now. */
  draftAttachmentsRef: RefObject<DraftAttachmentStore>
  /** A blank chat for a record from another tab to fill. */
  blank: () => Conversation
  /** Make text and files the session's own draft; resolves once they are. */
  handToSession: (
    id: string,
    text: string,
    files: Attachment[],
  ) => Promise<void>
  /** A panel of this tab shows the chat. */
  isOpen: (id: string) => boolean
  /** Tell the person something in the chat itself. Stable. */
  notice: (id: string, text: string) => void
}

/** The chat ids another tab changed, with what to do once it pauses. */
type Following = Map<string, ReturnType<typeof setTimeout>>

export function useUnsentChats({
  conversations,
  conversationsRef,
  setConversations,
  draftTextsRef,
  draftAttachmentsRef,
  blank,
  handToSession,
  isOpen,
  notice,
}: UnsentChatsHost) {
  /** The conversation each record was last written from, or read into. */
  const [keptFrom] = useState(
    () =>
      new Map(
        conversations
          .filter((c) => isRemembered(c.id))
          .map((c) => [c.id, c] as const),
      ),
  )
  /** The files each chat's store was last brought in line with. */
  const filesOf = useRef(new Map<string, Attachment[] | undefined>())
  /** Chats whose first send is on its way: the record and the files stay as
   *  they were until the session exists. */
  const sending = useRef(new Set<string>())
  const reading = useRef(new Set<string>())
  const handing = useRef(new Set<string>())
  /** Chats whose words and files are with the session already, while a file of
   *  another tab still is not. */
  const reached = useRef(new Set<string>())
  /** Chats this tab itself sent the first message of. */
  const sentHere = useRef(new Set<string>())
  /** Chats with a session typed in here since another tab changed the record. */
  const typedOn = useRef(new Set<string>())
  /** Chats that are not offered here while another tab sends them. */
  const hidden = useRef(new Set<string>())
  /** Chats whose session's files were taken up here once. */
  const joined = useRef(new Set<string>())

  const isWritten = useCallback(
    (c: Conversation) =>
      unsentText(c, draftTextsRef.current.get(c.id)).trim() !== '' ||
      (c.draftAttachments?.length ?? 0) > 0,
    [draftTextsRef],
  )

  /** It has its session, or was deleted: nothing of it stays in the browser. */
  const letGo = useCallback(
    (id: string) => {
      sending.current.delete(id)
      sentHere.current.delete(id)
      typedOn.current.delete(id)
      joined.current.delete(id)
      reached.current.delete(id)
      keptFrom.delete(id)
      filesOf.current.delete(id)
      forgetUnsentChat(id)
      void forgetUnsentFiles(id)
    },
    [keptFrom],
  )

  /** Record what was typed in a chat that has no session yet, or whose record
   *  is still being handed to it: until that is through, the record is what a
   *  reload would offer. */
  const keepText = useCallback(
    (id: string, text: string) => {
      const conv = conversationsRef.current.find((c) => c.id === id)
      if (!conv) return
      if (!isUnsent(conv)) {
        // Emptied, it has no record for now, and gets one with the next word.
        if (!keptFrom.has(id) && !isRemembered(id)) return
        if (!isHeard(id)) {
          typedOn.current.add(id)
          return
        }
      }
      // Emptied into a send, not by the person.
      if (!text && sending.current.has(id)) return
      sending.current.delete(id)
      // The live files: the conversation may not have their latest yet.
      const draftAttachments =
        draftAttachmentsRef.current.get(id) ?? conv.draftAttachments
      keepWritten(unsentChatOf({ ...conv, draftAttachments }, text))
    },
    [conversationsRef, draftAttachmentsRef, keptFrom],
  )

  /** The same for a file that came or went while the record is handed over. */
  const keepChips = useCallback(
    (id: string) => {
      const conv = conversationsRef.current.find((c) => c.id === id)
      const text = draftTextsRef.current.get(id)
      if (conv && !isUnsent(conv) && text !== undefined && isHeard(id))
        keepText(id, text)
    },
    [conversationsRef, draftTextsRef, keepText],
  )

  const patchFiles = useCallback(
    (
      id: string,
      change: (files: Attachment[]) => Attachment[],
      /** Leave a list alone that its session brought in the meantime. */
      onlyUnsent = false,
    ) => {
      const live =
        draftAttachmentsRef.current.get(id) ??
        conversationsRef.current.find((c) => c.id === id)?.draftAttachments
      if (!live) return
      const next = change(live)
      const shown = next.length > 0 ? next : undefined
      draftAttachmentsRef.current.set(id, next)
      setConversations((list) =>
        list.map((c) =>
          c.id === id && !(onlyUnsent && !isUnsent(c))
            ? { ...c, draftAttachments: shown }
            : c,
        ),
      )
      return shown
    },
    [conversationsRef, draftAttachmentsRef, setConversations],
  )

  /** Fetch the bytes of files that came back by name only. */
  const readFiles = useCallback(
    async (id: string, names: readonly Attachment[]) => {
      const wanted = names.filter((a) => !reading.current.has(a.id))
      if (wanted.length === 0) return
      for (const { id: file } of wanted) reading.current.add(file)
      const found = await loadUnsentFiles(id)
      for (const { id: file } of wanted) reading.current.delete(file)
      // Unreadable for now is not lost: a send tries again.
      if (!found) return
      const chat = conversationsRef.current.find((c) => c.id === id)
      // It got its session meanwhile: handing it over reads them once more, and
      // says what is lost.
      if (!chat || !isUnsent(chat)) return
      const chips = draftAttachmentsRef.current.get(id) ?? chat.draftAttachments
      const lost = wanted.filter(
        (a) => !found.has(a.id) && chips?.some((chip) => chip.id === a.id),
      )
      const isLost = (a: Attachment) =>
        !a.file && lost.some((other) => other.id === a.id)
      const files = patchFiles(
        id,
        (now) =>
          now
            .filter((a) => !isLost(a))
            .map((a) => (a.file ? a : { ...a, ...found.get(a.id) })),
        true,
      )
      // The same files, now with their bytes: nothing to write, least of all
      // over what another tab wrote meanwhile.
      if (lost.length === 0) filesOf.current.set(id, files)
      // Without its bytes it would go out as nothing at all.
      if (lost.length > 0) {
        notice(id, notReadBack(lost.map((a) => a.name)))
        // An open composer lets go of the chip, too.
        replaceLiveDraft(id, draftTextsRef.current.get(id))
      }
    },
    [conversationsRef, draftAttachmentsRef, draftTextsRef, patchFiles, notice],
  )

  /** Bring the file store and the record in line with a chat's chips. */
  const keepFiles = useCallback(
    async (c: Conversation) => {
      const files = c.draftAttachments ?? []
      const named = files.filter(isNameOnly)
      if (named.length > 0) {
        await readFiles(c.id, named)
        return
      }
      if (files.length === 0 && sending.current.has(c.id)) return
      sending.current.delete(c.id)
      const stored = await keepUnsentFiles(c.id, files)
      // Sent meanwhile: the record stays as it is until that went through.
      if (sending.current.has(c.id)) return
      const now = conversationsRef.current.find((other) => other.id === c.id)
      if (!now || !isUnsent(now)) return
      // Named in the record only now that the bytes are safe.
      const draftAttachments = draftAttachmentsRef.current.get(c.id)
      keepWritten(
        unsentChatOf(
          { ...now, draftAttachments: draftAttachments ?? files },
          draftTextsRef.current.get(c.id),
        ),
      )
      if (!stored && files.length > 0)
        notice(
          c.id,
          'This browser has no room to keep the attached files. They are lost when this tab closes.',
        )
    },
    [conversationsRef, draftAttachmentsRef, draftTextsRef, notice, readFiles],
  )

  /** Its session took the chat's place in the list: what only the record says
   *  stays in this tab until it is handed over. */
  const keepShowing = useCallback(
    (c: Conversation) => {
      const record = isHeard(c.id) ? loadUnsentChat(c.id) : null
      if (!record) return
      if (!record.placedDraft && draftTextsRef.current.get(c.id) === undefined)
        draftTextsRef.current.set(c.id, record.text)
      if (joined.current.has(c.id)) return
      joined.current.add(c.id)
      const live = draftAttachmentsRef.current.get(c.id)
      // An empty list is one that was sent or cleared.
      if (live?.length === 0) return
      const here = live ?? record.files ?? []
      const files = withStored(
        here,
        c.draftAttachments?.filter((a) => a.attachmentId) ?? [],
      )
      if (files.length === 0) return
      draftAttachmentsRef.current.set(c.id, files)
      patchFiles(c.id, (now) => now)
      // An open composer has to show what it didn't know, or the next change
      // there takes it away unseen.
      if (files.length > here.length)
        queueMicrotask(() =>
          replaceLiveDraft(c.id, draftTextsRef.current.get(c.id)),
        )
    },
    [draftAttachmentsRef, draftTextsRef, patchFiles],
  )

  /**
   * A chat got its session while this tab still holds something for it. The
   * record says whose words count. Gone: another tab sent them, and offering
   * them again would send them twice. Changed: another tab wrote on, so its
   * words and files replace the ones here. Still as this tab knows it: they
   * never went out (the answer to the send was lost, or they were typed after
   * it), and become the session's draft. So does what was typed here after
   * another tab handed the record over.
   */
  const handOver = useCallback(
    async (id: string) => {
      const own = isHeard(id) || isOnlyInTab(id)
      const record = own ? loadUnsentChat(id) : hearUnsentChat(id)
      // The other tab handed over what was left: the composer here stays.
      if (!record && reached.current.has(id) && !typedOn.current.has(id)) {
        letGo(id)
        handing.current.delete(id)
        return
      }
      const here = conversationsRef.current.find((c) => c.id === id)
      const mine =
        draftAttachmentsRef.current.get(id) ?? here?.draftAttachments ?? []
      const typed = own || (!record && typedOn.current.has(id))
      const text = typed
        ? (draftTextsRef.current.get(id) ?? record?.text ?? '')
        : (record?.text ?? '')
      const named = typed
        ? mine
        : (record?.files ?? []).map(
            (file) => mine.find((a) => a.id === file.id) ?? file,
          )
      try {
        const { attachments, unread } = await withBytes(id, named)
        if (unread) throw new Error('the files could not be read')
        // Written on while the files were read: what stands there now counts,
        // with the bytes that were found.
        const now = typed ? (draftTextsRef.current.get(id) ?? text) : text
        const read = new Map(attachments.map((a) => [a.id, a]))
        const live = typed ? draftAttachmentsRef.current.get(id) : undefined
        const gone = attachments.filter(
          (a) => isNameOnly(a) && (live ?? named).some((b) => b.id === a.id),
        )
        if (gone.length > 0) notice(id, notReadBack(gone.map((a) => a.name)))
        const files = (live ?? attachments)
          .map((a) => {
            const { file, dataUrl } = read.get(a.id) ?? {}
            return isNameOnly(a) && file ? { ...a, file, dataUrl } : a
          })
          .filter((a) => !isNameOnly(a))
        draftTextsRef.current.set(id, now)
        // Set first: a tab that only knew the record has no list to patch.
        draftAttachmentsRef.current.set(id, files)
        if (files.length > 0 || mine.length > 0) patchFiles(id, () => files)
        // A composer that shows them already keeps its caret.
        if (typed && gone.length === 0) publishLiveDraft(id, now)
        else replaceLiveDraft(id, now)
        if (now.trim() || files.length > 0) await handToSession(id, now, files)
        reached.current.add(id)
        // Letting go takes every file of the chat along. One that another tab
        // attached meanwhile goes to the session first. What the record named
        // before is not new: it may be gone here by the person's own hand.
        const known = new Set(
          [...(record?.files ?? []), ...named, ...files].map((a) => a.id),
        )
        const shown = () => {
          const chat = conversationsRef.current.find((c) => c.id === id)
          return {
            words: draftTextsRef.current.get(id) ?? chat?.draftText ?? now,
            chips:
              draftAttachmentsRef.current.get(id) ??
              chat?.draftAttachments ??
              files,
          }
        }
        for (;;) {
          // Heard, so that the words here count if it has to be tried again.
          const theirs = hearUnsentChat(id)?.files ?? []
          const { chips } = shown()
          const added = theirs.filter(
            (a) => !known.has(a.id) && !chips.some((b) => isSureCopy(b, a)),
          )
          if (added.length === 0) break
          for (const a of added) known.add(a.id)
          markKept(added)
          // By name at first. The composer has to know of them at once, or its
          // next change drops them.
          const listed = [...chips, ...added]
          draftAttachmentsRef.current.set(id, listed)
          patchFiles(id, () => listed)
          replaceLiveDraft(id, shown().words)
          const more = await withBytes(id, added)
          if (more.unread) throw new Error('the files could not be read')
          const read = new Map(more.attachments.map((a) => [a.id, a]))
          const live = (draftAttachmentsRef.current.get(id) ?? listed).map(
            (a) => (isNameOnly(a) ? (read.get(a.id) ?? a) : a),
          )
          const all = live.filter((a) => !isNameOnly(a))
          draftAttachmentsRef.current.set(id, all)
          patchFiles(id, () => all)
          const lost = live.filter(isNameOnly)
          if (lost.length > 0) {
            notice(id, notReadBack(lost.map((a) => a.name)))
            replaceLiveDraft(id, shown().words)
          }
          await handToSession(id, shown().words, all)
        }
        letGo(id)
        handing.current.delete(id)
      } catch {
        // Not written: the record stays, and a later change tries again.
        setTimeout(() => handing.current.delete(id), HAND_AGAIN_MS)
      }
    },
    [
      conversationsRef,
      draftAttachmentsRef,
      draftTextsRef,
      handToSession,
      letGo,
      notice,
      patchFiles,
    ],
  )

  /* Everything an unsent chat is set up with is kept with it, and one that got
     its session gives its words to it. */
  useEffect(() => {
    let kept = true
    for (const c of conversations) {
      const before = keptFrom.get(c.id)
      if (isUnsent(c)) {
        if (filesOf.current.get(c.id) !== c.draftAttachments) {
          filesOf.current.set(c.id, c.draftAttachments)
          void keepFiles(c)
        }
        if (before === c) continue
        // The live files know where they stand in the live words.
        const draftAttachments =
          c.draftAttachments &&
          (draftAttachmentsRef.current.get(c.id) ?? c.draftAttachments)
        const chat = unsentChatOf(
          { ...c, draftAttachments },
          draftTextsRef.current.get(c.id),
        )
        // One the browser had no room for is tried again with the next change.
        if (!isWritten(c) || keepChoices(chat)) keptFrom.set(c.id, c)
        else kept = false
      } else if (!c.draft && (before || isRemembered(c.id))) {
        if (handing.current.has(c.id)) continue
        // A session with a draft of its own.
        const written = draftTextsRef.current.get(c.id) !== undefined
        if (!written && c.draftText && !before) {
          letGo(c.id)
          continue
        }
        keepShowing(c)
        // Emptied by the send that made the session.
        const files = draftAttachmentsRef.current.get(c.id)?.length ?? 0
        if (draftTextsRef.current.get(c.id) === '' && files === 0) {
          letGo(c.id)
          continue
        }
        handing.current.add(c.id)
        // The tab that sent knows what is left over. Another one first gives
        // it the time to clear the record.
        if (sentHere.current.has(c.id)) void handOver(c.id)
        else setTimeout(() => void handOver(c.id), SETTLE_MS)
      } else if (
        c.draft &&
        isRemembered(c.id) &&
        draftTextsRef.current.get(c.id) === ''
      ) {
        // Sent on an engine without sessions: it stays a draft for good.
        letGo(c.id)
      }
    }
    // The old slot's text is kept with its chat by now.
    if (kept) forgetLegacyUnsentText()
  }, [
    conversations,
    draftAttachmentsRef,
    draftTextsRef,
    handOver,
    isWritten,
    keepFiles,
    keepShowing,
    keptFrom,
    letGo,
  ])

  // Once, at the start: what a closed tab left behind.
  useEffect(() => {
    void sweepUnsentFiles(unsentChatIds())
  }, [])

  /* What another tab of this browser writes, sends or discards. A chat both
     have open follows too: only one of them is being typed in, and
     `keepWritten` saves the words of a tab that was not heard yet. */
  useEffect(() => {
    const following: Following = new Map()
    /** Should that tab be gone without a word, it is offered again. */
    const waiting: Following = new Map()
    const follow = (id: string) => {
      following.delete(id)
      const here = conversationsRef.current.find((c) => c.id === id)
      // An open one stays as it is: somebody may be writing there, and its box
      // is that chat's. A send from it is refused meanwhile (`ChatView`).
      const isHidden = isGoingElsewhere(id) && !isOpen(id)
      const wasHidden = hidden.current.has(id)
      clearTimeout(waiting.get(id))
      if (isHidden) {
        hidden.current.add(id)
        waiting.set(
          id,
          setTimeout(() => follow(id), GOING_MS),
        )
        if (wasHidden) return
      } else hidden.current.delete(id)
      if (here && !isUnsent(here)) return
      // Its own words, written in the meantime, are nothing to follow.
      if (!isHidden && !wasHidden && isHeard(id)) return
      const chat = isHidden ? null : hearUnsentChat(id)
      // Gone there: a reload here must not bring it back.
      if (!chat && !isHidden && isReturned(id)) releaseMessage(id)
      // Deleted there while it starts here: the start needs what is chosen.
      if (!chat && isChatStarting(id)) return
      if (!chat && !here) return
      if (!chat && !isOpen(id)) {
        draftTextsRef.current.delete(id)
        draftAttachmentsRef.current.delete(id)
        keptFrom.delete(id)
        filesOf.current.delete(id)
        setConversations((list) => list.filter((c) => c.id !== id))
        publishLiveDraft(id, undefined)
        return
      }
      // Sent, discarded or emptied there: an open one is a blank chat here.
      const fresh = { ...blank(), id }
      const known = new Map(here?.draftAttachments?.map((a) => [a.id, a]))
      const theirs = chat
        ? unsentConversation(fresh, {
            ...chat,
            files: chat.files?.map((a) => known.get(a.id) ?? a),
          })
        : fresh
      draftTextsRef.current.set(id, chat && !chat.placedDraft ? chat.text : '')
      if (chat?.placedDraft) draftTextsRef.current.delete(id)
      draftAttachmentsRef.current.set(id, theirs.draftAttachments ?? [])
      // Nothing of ours to store, also when they took the last file away.
      if (theirs.draftAttachments?.every((a) => a.file) ?? true)
        filesOf.current.set(id, theirs.draftAttachments)
      // A message that came back here follows, too, for the next reload.
      if (chat)
        keepReturned(id, {
          text: chat.text,
          attachments: theirs.draftAttachments ?? [],
        })
      keptFrom.set(id, theirs)
      setConversations((list) =>
        list.some((c) => c.id === id)
          ? list.map((c) => (c.id === id ? theirs : c))
          : [theirs, ...list],
      )
      replaceLiveDraft(id, draftTextsRef.current.get(id))
    }
    // A send of this tab that ended with a crash is not another one's.
    const own = heldMessages().filter((held) => !held.returned)
    for (const { chatId } of own) tellGoingEnded(chatId)
    // This tab was opened while another one sends.
    for (const id of unsentChatIds()) if (isGoingElsewhere(id)) follow(id)
    const off = subscribeUnsentChats((id) => {
      if (!following.has(id))
        following.set(
          id,
          setTimeout(() => follow(id), FOLLOW_MS),
        )
    })
    return () => {
      off()
      for (const timer of following.values()) clearTimeout(timer)
      for (const timer of waiting.values()) clearTimeout(timer)
    }
  }, [
    blank,
    conversationsRef,
    draftAttachmentsRef,
    draftTextsRef,
    isOpen,
    keptFrom,
    setConversations,
  ])

  /** Take an unsent chat away, files and all; what is returned undoes it. */
  const takeAway = useCallback(
    (id: string) => {
      const chat = conversationsRef.current.find((c) => c.id === id)
      if (!chat || !isUnsent(chat) || !isWritten(chat)) return null
      const text = draftTextsRef.current.get(id)
      const files = draftAttachmentsRef.current.get(id)
      claimDraftSend(id)
      forgetUnsentChat(id)
      retireChatDraftSeed(id)
      draftTextsRef.current.delete(id)
      draftAttachmentsRef.current.delete(id)
      keptFrom.delete(id)
      filesOf.current.delete(id)
      publishLiveDraft(id, undefined)
      setConversations((list) => list.filter((c) => c.id !== id))
      return {
        /** `false` when something else stands in its place by now. */
        undo: (): boolean => {
          const now = conversationsRef.current.find((c) => c.id === id)
          if (now && (!isUnsent(now) || isWritten(now))) return false
          if (text !== undefined) draftTextsRef.current.set(id, text)
          if (files) draftAttachmentsRef.current.set(id, files)
          keptFrom.delete(id)
          filesOf.current.delete(id)
          restoreChatDraftSeed(id)
          if (text?.trim()) keepWritten(unsentChatOf(chat, text))
          setConversations((list) => [
            { ...chat },
            ...list.filter((c) => c.id !== id),
          ])
          replaceLiveDraft(id, text)
          return true
        },
        commit: () => void forgetUnsentFiles(id),
      }
    },
    [
      conversationsRef,
      draftAttachmentsRef,
      draftTextsRef,
      isWritten,
      keptFrom,
      setConversations,
    ],
  )

  /** The first send begins: the composer empties itself, not the person. */
  const beginSend = useCallback((id: string) => {
    sending.current.add(id)
    sentHere.current.add(id)
  }, [])

  /** It didn't go out: an empty composer is the person's own doing again. */
  const endSend = useCallback(
    (id: string) => {
      sending.current.delete(id)
      const chat = conversationsRef.current.find((c) => c.id === id)
      // Without a session of this tab's making, another tab may send it next.
      if (chat && isUnsent(chat)) sentHere.current.delete(id)
    },
    [conversationsRef],
  )

  return {
    isWritten,
    keepText,
    keepChips,
    takeAway,
    letGo,
    beginSend,
    endSend,
  }
}
