/**
 * One question to several models: which ones an unsent chat asks. Like T3
 * Code's, it is kept beside the chat for as long as the page is open, so
 * another chat in between doesn't lose it.
 */
import { useSyncExternalStore } from 'react'
import type { ComposerSubmitPayload } from '@/components/chat/composer/host'
import type { ProviderOptionSelection } from '@/components/chat/model-picker/lib/types'
import { modelNameFromId } from '@/components/chat/model-picker-presentation'
import { GATE_ANSWERS_MS, inTime, readApprovalMode } from '@/lib/approval-mode'
import {
  dismissBackgroundNotice,
  noticeBackgroundStart,
} from '@/lib/background-notices'
import { copyAgentOptions } from '@/lib/copy-agent-options'
import { errText } from '@/lib/errors'
import { holdMessage, releaseMessage } from '@/lib/held-message'
import {
  type BackgroundDeps,
  draftLike,
  giveBack,
  startInBackground,
} from '@/lib/start-in-background'
import type {
  Conversation,
  ModelId,
  SpeedLevel,
  ThinkingLevel,
} from '@/types/chat'

export interface ModelChoice {
  harness: string
  model: ModelId
  thinkingLevel: ThinkingLevel
  speed?: SpeedLevel
  modelOptions?: ProviderOptionSelection[]
}

const chosen = new Map<string, readonly ModelChoice[]>()
const listeners = new Set<() => void>()

/** Two or more; null while the chat asks its own model only. */
export function severalModels(chatId: string): readonly ModelChoice[] | null {
  return chosen.get(chatId) ?? null
}

export function setSeveralModels(
  chatId: string,
  next: readonly ModelChoice[] | null,
): void {
  if (next && next.length > 1) chosen.set(chatId, next)
  else if (!chosen.delete(chatId)) return
  for (const listener of listeners) listener()
}

export function useSeveralModels(
  chatId: string,
): readonly ModelChoice[] | null {
  const read = () => severalModels(chatId)
  return useSyncExternalStore(subscribe, read, read)
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

const same = (a: ModelChoice, b: ModelChoice) =>
  a.harness === b.harness && a.model === b.model

/** Adds the model, or takes it out if it is among them. */
export function toggleModel(
  now: readonly ModelChoice[],
  choice: ModelChoice,
): readonly ModelChoice[] {
  return now.some((one) => same(one, choice))
    ? now.filter((one) => !same(one, choice))
    : [...now, choice]
}

/** One unsent chat per model, with everything else that was chosen in `chat`. */
export function chatsFor(
  chat: Conversation,
  choices: readonly ModelChoice[],
  /** Whether a harness starts a chat from an agent profile. */
  takesProfiles: (harness: string) => boolean,
): Conversation[] {
  return choices.map(({ harness, ...choice }) =>
    draftLike(chat, {
      ...choice,
      // Named also when absent: another model's must not come along.
      speed: choice.speed,
      modelOptions: choice.modelOptions,
      harness,
      ...(takesProfiles(harness) ? {} : { agentProfile: undefined }),
    }),
  )
}

/** The chat's own model goes with what is chosen in the chat now. */
export function withOwn(
  choices: readonly ModelChoice[],
  own: ModelChoice,
): readonly ModelChoice[] {
  return choices.map((choice) => (same(choice, own) ? own : choice))
}

const harnessOf = ({ harness }: Conversation) => harness

/** Why no worktrees can be made for the folder the person sees. */
function noWorktrees(chat: Conversation): string | null {
  if (chat.noProject)
    return 'several models each need a git worktree, and this chat has no project. Pick a project first'
  if (chat.keepFolder)
    return 'several models each need a new git worktree, but this chat is set to stay in its folder. Pick the project itself first'
  return null
}

/** The mode of `chat` for all of them. "Stored" is its own to read: the new
 *  chats have none yet, and would get the default for new chats. Every gate
 *  can say it, so one that has no such function is only starting. */
async function modeOf(
  chat: Conversation,
  { permissionMode }: BackgroundDeps,
): Promise<BackgroundDeps['permissionMode']> {
  if (permissionMode !== 'stored') return permissionMode
  const own = await inTime(readApprovalMode(chat.id), GATE_ANSWERS_MS)
  if (own === undefined)
    throw new Error(
      "the approval gate is still starting, so this chat's permission mode isn't known. Send it again in a moment",
    )
  return own
}

/**
 * Sends `message` to every one of `choices`, each in a chat and a worktree of
 * its own. `chat` stays the unsent one it is, free for the next question. If
 * the worktrees can't be made none starts, and message and choices are back in
 * it; one chat that is refused later is a draft with the message, and the
 * others go on.
 */
export async function askSeveral(
  message: ComposerSubmitPayload,
  chat: Conversation,
  choices: readonly ModelChoice[],
  takesProfiles: (harness: string) => boolean,
  deps: BackgroundDeps,
): Promise<void> {
  const title = message.text
  const of = choices.length
  setSeveralModels(chat.id, null)
  // An earlier try from here is being made good.
  dismissBackgroundNotice(chat.id)
  // Making worktrees takes a while. A reload finds the message in this one
  // until the chats hold it themselves; `chat` may hold the next by then.
  const keeper = draftLike(chat)
  // Two questions in a row are two notices.
  const notice = { key: keeper.id, chatId: chat.id, title }
  holdMessage(keeper, message.text, message.attachments)
  noticeBackgroundStart({ ...notice, several: { of } })
  try {
    // The composer empties the draft right after its send.
    await Promise.resolve()
    const why = noWorktrees(chat)
    if (why) throw new Error(why)
    const permissionMode = await modeOf(chat, deps)
    const chats = chatsFor(chat, choices, takesProfiles)
    // An agent the person set up here before moving on to another counts too.
    const agents = new Set(chats.filter(deps.keepsOptions).map(harnessOf))
    await Promise.all(
      [...agents].map((harness) =>
        copyAgentOptions(
          { ...chat, harness },
          chats.filter((one) => harnessOf(one) === harness),
        ),
      ),
    )
    const starts = await startInBackground(message, chats, {
      ...deps,
      permissionMode,
      onPlaced: () => {
        releaseMessage(keeper.id)
        dismissBackgroundNotice(keeper.id)
      },
      onStart: (start, at) => {
        const { chatId, reason, unsure } = start
        if (reason !== undefined)
          noticeBackgroundStart({
            chatId,
            title,
            reason: `${modelNameFromId(choices[at].model)}: ${reason}`,
            unsure,
          })
        deps.onStart?.(start, at)
      },
    })
    const started = starts.filter(({ state }) => state === 'started')
    if (started.length > 0)
      noticeBackgroundStart({
        ...notice,
        chatId: started[0].chatId,
        several: { of, started: started.length },
      })
  } catch (err) {
    releaseMessage(keeper.id)
    if (!severalModels(chat.id)) setSeveralModels(chat.id, choices)
    giveBack(message, chat.id, deps)
    const reason = errText(err)
    // The chat's own from here on: sending it again clears it.
    dismissBackgroundNotice(keeper.id)
    noticeBackgroundStart({
      chatId: chat.id,
      title,
      reason: reason.includes('no git repository')
        ? `${reason}. Several models at once get a git worktree each`
        : reason,
    })
  }
}
