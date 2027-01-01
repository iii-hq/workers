/**
 * Starts new chats from one message without a view of them: the composer's
 * "Start in background".
 *
 * What was written is never lost. A chat that does not start keeps the words
 * and the files as its draft, with the reason. Only when no chat was touched
 * does this throw, and then the message is still the caller's.
 */

import { optionChanges } from '@/components/chat/agent-options/use-agent-options'
import type { ComposerSubmitPayload } from '@/components/chat/composer/host'
import { effectiveSpeed, speedOptionsFor } from '@/components/chat/SpeedControl'
import {
  draftWithPulledBack,
  filesWithPulledBack,
} from '@/components/chat/stop-queued'
import {
  agentIdForSend,
  DEFAULT_SYSTEM_PROMPT_STATE,
  selectionForSend,
  skillSelectionForSend,
} from '@/components/chat/system-prompt-selection'
import { getChatProjectsState } from '@/hooks/use-chat-projects'
import {
  type ConversationsApi,
  deriveTitle,
  emptyConversation,
  uid,
} from '@/hooks/use-conversations'
import {
  GATE_ANSWERS_MS,
  inTime,
  pickApprovalMode,
  readApprovalMode,
} from '@/lib/approval-mode'
import { expandAttachments } from '@/lib/attachments'
import {
  hasStorableAttachments,
  linkStoredAttachments,
  uploadAttachments,
} from '@/lib/attachments/store'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { predictedUserEntryId } from '@/lib/backend/harness-send'
import type { ChatBackend, ChatStreamOptions } from '@/lib/backend/types'
import {
  backgroundNotices,
  dismissBackgroundNotice,
  noticeBackgroundStart,
  noticeInterrupted,
} from '@/lib/background-notices'
import { folderSetup, onFolderSetups } from '@/lib/chat-folder-setup'
import {
  beginChatStart,
  type ChatStart,
  chatStarted,
  keepChatStart,
  startChatsTogether,
  startNewChat,
} from '@/lib/chat-start'
import type { CreatedWorktree } from '@/lib/chat-worktree'
import { refillComposers } from '@/lib/composer-refills'
import { errText } from '@/lib/errors'
import { expandFileMentions, parseFileMentions } from '@/lib/file-mentions'
import { isGoingElsewhere } from '@/lib/going-chats'
import {
  type HasMessage,
  heldArrived,
  heldMessages,
  holdMessage,
  holdOn,
  holdSent,
  isMessageHeld,
  isOurs,
  releaseMessage,
  returnMessage,
} from '@/lib/held-message'
import { getIiiClient } from '@/lib/iii-client'
import { readableCommand } from '@/lib/project-scripts'
import { scriptRunsOf, subscribeScriptRuns } from '@/lib/script-runs'
import { newMessageId } from '@/lib/session-id'
import { setUpWorktree } from '@/lib/setup-script'
import { expandSlashInvocations } from '@/lib/slash-commands'
import { takeBack } from '@/lib/unused-worktrees'
import { activateWorkingDir } from '@/lib/working-dir'
import { messageGoesOut, notSent, waitsAgain } from '@/lib/worktree-ahead'
import {
  type Attachment,
  type Conversation,
  DEFAULT_THINKING_LEVEL,
  type ModelOption,
} from '@/types/chat'

/** How long a repeat waits for the connection to come back. */
const RECONNECT_MS = 30_000

export interface BackgroundStart {
  chatId: string
  /** `draft`: it did not start; the words and files are its draft.
      `deleted`: somebody deleted it meanwhile, and nothing was sent. */
  state: 'started' | 'draft' | 'deleted'
  reason?: string
  /** Nobody could say whether the message arrived all the same. */
  unsure?: boolean
  /** What the person should know although it started (a file not read). */
  notices: string[]
}

export interface BackgroundDeps {
  chats: Pick<
    ConversationsApi,
    | 'addDraft'
    | 'ensureSession'
    | 'hasConversation'
    | 'appendMessage'
    | 'settleUnsentMessage'
    | 'getDraftText'
    | 'setDraftText'
    | 'getDraftAttachments'
    | 'setDraftAttachments'
    | 'beginFirstSend'
    | 'endFirstSend'
  >
  /** `harness::send` without following the answer. */
  send: NonNullable<ChatBackend['queueMessage']>
  /** Whether a message whose send failed has arrived all the same. */
  hasMessage?: ChatBackend['hasMessage']
  /** The chat's model; undefined when nothing offers it any more. */
  modelOf: (
    chat: Conversation,
  ) => ModelOption | undefined | Promise<ModelOption | undefined>
  /** The harness a send names; undefined on an engine without the catalogue. */
  harnessOf: (chat: Conversation) => string | undefined
  /** The mode the person sees; `stored` while the composer names none yet.
      Then the message waits until it is read: the chat's own, else the default
      for new chats. Null without a gate. */
  permissionMode: PermissionMode | 'stored' | null
}

/**
 * An unsent chat with the choices of `chat` and nothing that was written in
 * it. It is not in the list yet. A worktree is one chat's, so a chat that
 * works in one hands on its project's own folder.
 */
export function draftLike(
  chat: Conversation,
  own: Partial<Conversation> = {},
): Conversation {
  const empty = emptyConversation(
    chat.model,
    chat.thinkingLevel ?? DEFAULT_THINKING_LEVEL,
    undefined,
    chat.speed,
  )
  return {
    ...empty,
    harness: chat.harness,
    agentProfile: chat.agentProfile,
    systemPrompt: chat.systemPrompt,
    skills: chat.skills,
    memoryBank: chat.memoryBank,
    // What workers' composer controls keep. A started chat's has its history.
    ...(chat.draft ? { sessionMetadata: chat.sessionMetadata } : {}),
    ...(chat.keepFolder
      ? projectPlace(chat.projectId)
      : {
          workingDir: chat.workingDir,
          projectId: chat.projectId,
          noProject: chat.noProject,
        }),
    ...own,
  }
}

/** Nothing for a project that is gone, or not read yet. */
function projectPlace(
  projectId: string | undefined,
): Pick<Conversation, 'workingDir' | 'projectId'> {
  const folder = getChatProjectsState().projects.find((p) => p.id === projectId)
    ?.folders[0]
  return folder ? { workingDir: folder, projectId } : {}
}

/**
 * `drafts` are unsent chats, each with its own choices; one that is not in the
 * list yet is added once it is sure to start or to keep the message. Several
 * get a worktree each from one commit, or none starts. The answers come in the
 * order of `drafts`.
 */
export async function startInBackground(
  message: ComposerSubmitPayload,
  drafts: readonly Conversation[],
  deps: BackgroundDeps,
): Promise<BackgroundStart[]> {
  // Before anything waits: the composer empties itself next, which is not the
  // person throwing the unsent chat and its files away.
  for (const { id } of drafts) deps.chats.beginFirstSend?.(id)
  let places: ChatStart[] = []
  if (drafts.length > 1)
    try {
      places = await startChatsTogether(drafts[0], drafts.length)
    } catch (err) {
      for (const { id } of drafts) deps.chats.endFirstSend?.(id)
      throw err
    }
  return Promise.all(
    drafts.map((draft, at) => startOne(message, draft, places[at], deps)),
  )
}

async function startOne(
  message: ComposerSubmitPayload,
  draft: Conversation,
  place: ChatStart | undefined,
  deps: BackgroundDeps,
): Promise<BackgroundStart> {
  const { id } = draft
  const notices: string[] = []
  const elsewhere = isGoingElsewhere(id)
  const begun = elsewhere ? null : beginChatStart(id)
  // Its first message is on the way already; this one must not replace it.
  if (!begun) {
    if (place?.worktree) void takeBack(place.worktree.path)
    // The composer empties the draft right after its send.
    await Promise.resolve()
    giveBack(message, id, deps)
    return {
      chatId: id,
      state: 'draft',
      reason: elsewhere
        ? 'another tab is sending the first message of this chat right now'
        : 'this chat is starting already',
      notices,
    }
  }
  deps.chats.addDraft({
    ...draft,
    ...(draft.titleManual ? {} : { title: deriveTitle(message.text) }),
  })
  const stopped = begun.stopped.then((): never => {
    throw new Error('stopped before it was sent')
  })
  // Every wait ends when somebody stops the chat.
  const orStop = <T>(work: Promise<T>): Promise<T> =>
    Promise.race([work, stopped])
  stopped.catch(() => undefined)
  let goesOn = true
  let hasSession = false
  let unsure = false
  const messageId = newMessageId()
  const row = predictedUserEntryId(messageId)
  const sentAt = Date.now()

  try {
    holdMessage(draft, message.text, message.attachments, {
      id: row,
      createdAt: sentAt,
    })
    const harness = deps.harnessOf(draft)
    const model = await orStop(offeredModel(draft, deps))
    await orStop(Promise.resolve(optionChanges(id, harness)))

    // What was made while it was written is taken; with a place it has its own.
    if (place) notSent(id)
    else messageGoesOut(id)
    const start = place ?? (await startWatched(draft, message.text, orStop))
    const folder = start?.folder ?? draft.workingDir ?? null
    if (folder && !start?.worktree) await orStop(checkFolder(folder))
    await orStop(
      deps.chats.ensureSession(
        id,
        message.text,
        start?.folder
          ? {
              workingDir: start.folder,
              ...(start.worktree ? { keepFolder: true } : {}),
              ...(start.projectId ? { projectId: start.projectId } : {}),
            }
          : undefined,
      ),
    )
    hasSession = true
    chatStarted(id)
    if (start?.notice)
      deps.chats.appendMessage(id, {
        id: uid(),
        role: 'system',
        content: start.notice,
        tone: 'info',
        createdAt: Date.now(),
      })
    holdOn(id)
    if (start?.worktree)
      await orStop(setUp(id, message.text, start.worktree, stopped))

    const { mentioned, ...carried } = await orStop(
      readMessage(message, id, folder, model, notices),
    )
    const attachments = [...message.attachments, ...mentioned]
    const options: ChatStreamOptions = {
      ...choicesForSend(draft, model),
      ...carried,
      ...(harness ? { harness } : {}),
      sessionId: id,
      messageId,
      workingDir: folder,
      approvalGateAvailable: deps.permissionMode !== null,
    }
    if (deps.permissionMode)
      await orStop(
        inTime(
          permit(id, deps.permissionMode, () => goesOn),
          GATE_ANSWERS_MS,
        ),
      )
    // As in an open chat: it shows at once, and asks for the chat's title.
    deps.chats.appendMessage(id, {
      id: row,
      role: 'user',
      content: message.text,
      ...(attachments.length > 0 ? { attachments } : {}),
      createdAt: sentAt,
    })
    // From here on Stop is the harness's, as in any chat. A reload finds the
    // message until its answer is here.
    holdSent(id, row)
    begun.end()
    try {
      await sendOnce(id, message, model.id, options, deps.send)
    } catch (err) {
      const arrived = await deps.hasMessage?.(id, row)
      if (!arrived) {
        unsure = Boolean(deps.hasMessage) && arrived === undefined
        deps.chats.settleUnsentMessage(id, row, { keepRow: unsure })
        throw unsure
          ? new Error(`${errText(err)}. Look before you send it again`)
          : err
      }
    }
    releaseMessage(id)
    return { chatId: id, state: 'started', notices }
  } catch (err) {
    goesOn = false
    if (!deps.chats.hasConversation(id)) {
      releaseMessage(id)
      // What was made for it goes too, now that this start has let go of it.
      begun.end()
      notSent(id)
      return { chatId: id, state: 'deleted', notices }
    }
    // Made for this chat, and nothing has run in it: its next try gets it.
    if (place && !hasSession) keepChatStart(draft, place)
    begun.end()
    returnMessage(id)
    giveBack(message, id, deps)
    waitsAgain(draft)
    return {
      chatId: id,
      state: 'draft',
      reason: errText(err),
      ...(unsure ? { unsure } : {}),
      notices,
    }
  } finally {
    begun.end()
  }
}

/** The project's setup script, as for a chat on screen. When it asks first,
    nobody would see that here: a notice says so until it is answered. */
function setUp(
  chatId: string,
  title: string,
  worktree: CreatedWorktree,
  stopped: Promise<never>,
): Promise<void> {
  const ready = setUpWorktree(chatId, worktree)
  const asking = () =>
    scriptRunsOf(chatId).find((run) => run.state === 'asking')
  const asks = asking()
  if (!asks) return ready
  noticeBackgroundStart({
    chatId,
    title,
    asks: readableCommand(asks.name),
    ...(asks.holds ? { holds: true } : {}),
  })
  const off = subscribeScriptRuns(() => {
    if (asking()) return
    off()
    dismissBackgroundNotice(chatId)
  })
  // The chat has the message back then, and another notice says so.
  if (asks.holds) stopped.catch(off)
  return ready
}

/**
 * On boot: which messages a reload left on their way, in chats that have a
 * session. Opening the chat puts one that did not arrive into its composer.
 */
export async function noticeInterruptedSends(
  hasMessage?: HasMessage,
): Promise<void> {
  for (const held of heldMessages(true)) {
    // One that this page sends, or knows of, needs no such word.
    if (isOurs(held.chatId)) continue
    const arrived = await heldArrived(held, hasMessage)
    // Opened meanwhile, it says so itself.
    if (arrived || !isMessageHeld(held.chatId) || isOurs(held.chatId)) continue
    noticeInterrupted(held.chatId, held.text, arrived === undefined)
  }
}

/** A worktree that can't be made asks in its chat what to do, and nobody looks
    at that one: a line says so until it is decided. */
async function startWatched(
  draft: Conversation,
  title: string,
  orStop: <T>(work: Promise<T>) => Promise<T>,
): Promise<ChatStart | null> {
  const chatId = draft.id
  let asks = false
  const look = (failed: boolean) => {
    if (failed === asks) return
    asks = failed
    const reason = 'its worktree could not be made'
    if (failed) noticeBackgroundStart({ chatId, title, reason, waits: true })
    // Only its own line, not one that came after it.
    else if (backgroundNotices().some((n) => n.chatId === chatId && n.waits))
      dismissBackgroundNotice(chatId)
  }
  const off = onFolderSetups(() =>
    look(folderSetup(chatId)?.phase === 'failed'),
  )
  try {
    return await orStop(startNewChat(draft))
  } finally {
    off()
    look(false)
  }
}

/** A chat that starts never moves to another folder without a word. */
async function checkFolder(folder: string): Promise<void> {
  const found = await activateWorkingDir(folder)
  if (
    found.status === 'recovered' ||
    (found.status === 'unavailable' && found.missing)
  )
    throw new Error(`its folder no longer exists (${folder})`)
}

/** Never another model without a word: the person picked this one. */
async function offeredModel(
  draft: Conversation,
  { modelOf }: BackgroundDeps,
): Promise<ModelOption> {
  if (!draft.model) throw new Error('select a model before sending')
  const model = await modelOf(draft)
  if (!model)
    throw new Error("this model isn't available any more. Pick another one")
  return model
}

/**
 * A chat gets its mode and the engine's allowed functions when it is first
 * read, and this one may never have been on screen. Throws when they can't be
 * set: no message runs in a mode other than the one the person sees.
 */
async function permit(
  id: string,
  seen: PermissionMode | 'stored',
  goesOn: () => boolean,
): Promise<void> {
  const mode = await readApprovalMode(id)
  // Given back meanwhile: what the person picks in it now is newer.
  if (seen === 'stored' || mode === seen || !goesOn()) return
  await pickApprovalMode(id, seen)
}

function choicesForSend(
  draft: Conversation,
  model: ModelOption,
): ChatStreamOptions {
  const first = { turnEstablished: false, willQueue: false }
  const prompt = draft.systemPrompt ?? DEFAULT_SYSTEM_PROMPT_STATE
  // A profile brings its own prompt and skills; the harness refuses both.
  const agent = draft.agentProfile?.id ?? agentIdForSend(prompt, first)
  return {
    thinkingLevel: draft.thinkingLevel ?? DEFAULT_THINKING_LEVEL,
    ...(speedOptionsFor(model).length > 0
      ? { speed: effectiveSpeed(model, draft.speed) }
      : {}),
    ...(agent
      ? { agent }
      : {
          systemPrompt: selectionForSend(prompt, false),
          skills: skillSelectionForSend(draft.skills, first),
        }),
  }
}

/** What the message carries beside its words. A part that can't be read is a
    notice, never a stopped send, as in an open chat. Of a file named in the
    words the lines go along; a whole one is the agent's to read. */
async function readMessage(
  message: ComposerSubmitPayload,
  sessionId: string,
  folder: string | null,
  model: ModelOption,
  notices: string[],
): Promise<
  Pick<
    ChatStreamOptions,
    'attachedBlocks' | 'attachedImages' | 'attachedFiles'
  > & { mentioned: Attachment[] }
> {
  const blocks: string[] = []
  const mentioned: Attachment[] = []
  const mentions = folder ? parseFileMentions(message.text) : []
  if (folder && mentions.length > 0) {
    const read = await expandFileMentions(folder, mentions)
    blocks.push(...read.blocks)
    for (const { path, size } of read.attachments)
      mentioned.push({
        id: `mention-${path}`,
        name: path,
        size,
        type: 'text/x-file-mention',
      })
    for (const { path, reason } of read.failures)
      notices.push(`could not attach ${path}: ${reason}`)
  }
  const files: Pick<ChatStreamOptions, 'attachedImages' | 'attachedFiles'> = {}
  if (hasStorableAttachments(message.attachments)) {
    // Each chat stores its own copy: a file belongs to one session.
    const stored = await uploadAttachments(sessionId, message.attachments)
    const read = await expandAttachments(
      linkStoredAttachments(message.attachments, stored.uploaded),
      { vision: model.supportsVision, model: model.id },
    )
    blocks.push(...read.blocks)
    if (stored.blocks.length > 0) files.attachedFiles = stored.blocks
    if (read.images.length > 0) files.attachedImages = read.images
    for (const { name, reason } of stored.failures)
      notices.push(`could not store ${name}: ${reason}`)
    for (const { name, reason } of read.failures)
      notices.push(`could not read ${name}: ${reason}`)
  }

  for (const skill of await expandSlashInvocations(message.text.trim())) {
    if (skill.status === 'attached') blocks.push(skill.block)
    else notices.push(`could not attach ${skill.command}`)
  }
  return {
    ...files,
    ...(blocks.length > 0 ? { attachedBlocks: blocks } : {}),
    mentioned,
  }
}

/** An answer can get lost although the message arrived. The repeat has the
    same key, so the harness takes the message once. It waits for the
    connection: what lost the answer would lose the repeat as well. Until
    then the chat is starting again, and Stop keeps it from going out. */
async function sendOnce(
  id: string,
  message: ComposerSubmitPayload,
  model: string,
  options: ChatStreamOptions,
  send: BackgroundDeps['send'],
): Promise<void> {
  const words = message.text || '(attachments only)'
  try {
    await send(words, model, options)
  } catch {
    const again = beginChatStart(id)
    const stopped = await Promise.race([connected(), again?.stopped])
    again?.end()
    if (stopped) throw new Error('stopped before it was sent')
    await send(words, model, options)
  }
}

async function connected(): Promise<void> {
  const client = await getIiiClient()
  let off = () => {}
  await new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, RECONNECT_MS)
    off = client.addConnectionStateListener((state) => {
      if (state !== 'connected') return
      clearTimeout(timer)
      resolve()
    })
  })
  off()
}

/** Ahead of what was typed in the chat meanwhile, as any message that was not
    sent, and in the composer of a view that is open. */
function giveBack(
  message: ComposerSubmitPayload,
  id: string,
  { chats }: BackgroundDeps,
): void {
  chats.endFirstSend?.(id)
  const back = [{ id: 'not-sent', ...message }]
  const files = filesWithPulledBack(chats.getDraftAttachments(id), back)
  const text = draftWithPulledBack(chats.getDraftText(id), back)
  if (files.length > 0) chats.setDraftAttachments(id, files)
  chats.setDraftText(id, text)
  refillComposers(id)
}
