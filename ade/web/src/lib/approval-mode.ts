/**
 * The permission mode and the allowlist of each open chat, as the approval
 * gate has them.
 *
 * The gate reads and writes a chat's record as a whole, so everything that
 * reads or changes it goes one after the other, the same for every view of the
 * chat, and also when nobody waits for it any more. What was asked last is
 * what holds in the end, and what is shown.
 */
import { loadApprovalGateDefaults } from '@/lib/backend/approval-gate-config'
import {
  type ApprovalSettings,
  addAlwaysAllow,
  approvalGateListed,
  DEFAULT_APPROVAL_SETTINGS,
  GATE_GIVES_UP_MS,
  getApprovalSettings,
  type PermissionMode,
  setApprovalMode,
} from '@/lib/backend/approval-settings'
import { errText, isFunctionNotFound } from '@/lib/errors'

/** A message waits this long for the gate at most. */
export const GATE_ANSWERS_MS = 10_000

/** Nobody can say any more which mode holds: a message that waits for it is not
    sent. */
export class ApprovalGateGone extends Error {
  name = 'ApprovalGateGone'
  constructor() {
    super(
      'the approval gate or the harness is still starting, or went away. Try again in a moment',
    )
  }
}

export interface ApprovalState {
  settings: ApprovalSettings
  /**
   * - `known`: the mode is the gate's, or was just picked and is on its way.
   * - `unread`: it could not be read, or the gate takes too long.
   * - `none`: the gate is there and has no such function: it is too old, or
   *   just starting.
   */
  status: 'reading' | 'known' | 'unread' | 'none'
  /** The last pick, when it failed, and why. It may hold all the same: that
      is known once the mode is read again. */
  refused?: { mode: PermissionMode; reason: string }
}

interface Chat {
  state: ApprovalState
  /** Done once everything asked so far is, also what failed. */
  queue: Promise<void>
  /** How much of it is still to come, and the number of the last. */
  out: number
  last: number
  picks: number
  /** The last one whose end is on screen. */
  picksSeen: number
  /** The last pick the gate did not take. */
  failed: { pick: number; err: unknown } | null
  readError: unknown
  /** The defaults for new chats have been written to this chat's record, so
      the page does not write them again while it still holds the chat. */
  defaultsWritten: boolean
  viewers: Set<() => void>
}

const UNREAD: ApprovalState = {
  settings: DEFAULT_APPROVAL_SETTINGS,
  status: 'reading',
}
const chats = new Map<string, Chat>()
/** The gate has answered for some chat: it is not one that keeps no modes. */
let keepsModes = false

function chatOf(sessionId: string): Chat {
  let chat = chats.get(sessionId)
  if (!chat) {
    chat = {
      state: UNREAD,
      queue: Promise.resolve(),
      out: 0,
      last: 0,
      picks: 0,
      picksSeen: 0,
      failed: null,
      readError: null,
      defaultsWritten: false,
      viewers: new Set(),
    }
    chats.set(sessionId, chat)
  }
  return chat
}

/** Nothing is kept of a chat that is closed and has nothing under way, except
    that a pick failed: the person may have left before it was shown. */
function drop(sessionId: string, chat: Chat): void {
  if (chat.out > 0 || chat.viewers.size > 0 || chat.state.refused) return
  if (chats.get(sessionId) === chat) chats.delete(sessionId)
}

function show(chat: Chat, state: Partial<ApprovalState>): void {
  chat.state = { ...chat.state, ...state }
  for (const viewer of chat.viewers) viewer()
}

/** `work` behind all that was asked before. Its answer is shown unless
    something newer was asked since. */
function enqueue(
  sessionId: string,
  work: () => Promise<ApprovalSettings>,
): Promise<void> {
  const chat = chatOf(sessionId)
  const mine = ++chat.last
  chat.out++
  const run = chat.queue.then(work).then(
    (settings) => {
      chat.out--
      keepsModes = true
      // The gate has that pick after all.
      if (chat.state.refused?.mode === settings.mode)
        show(chat, { refused: undefined })
      if (chat.last === mine) show(chat, { settings, status: 'known' })
    },
    (err) => {
      chat.out--
      throw err
    },
  )
  chat.queue = run
    .catch(() => {})
    .then(() => {
      drop(sessionId, chat)
    })
  return run
}

/** A stored chat can have a zero timestamp too — after an allowlist-only edit,
    for one — so the timestamp alone cannot say the gate has nothing stored for
    it. The defaults for new chats are only for a chat the gate still names its
    default. */
export function canSeedApprovalDefaults(settings: ApprovalSettings): boolean {
  return settings.source === 'defaults' && settings.mode_set_at === 0
}

/** What the gate has for the chat. A chat the gate has nothing stored for gets
    the mode and the allowlist that the settings name for new chats. */
async function readSettings(
  sessionId: string,
  chat: Chat,
): Promise<ApprovalSettings> {
  const read = await getApprovalSettings(sessionId)
  if (chat.defaultsWritten || !canSeedApprovalDefaults(read)) return read
  let next = read
  try {
    const deployment = await inTime(
      loadApprovalGateDefaults(),
      GATE_GIVES_UP_MS,
    )
    // Read once more right before the first write: the record may have been
    // written since, and a write whose answer was lost is not sent again.
    const checked = await getApprovalSettings(sessionId)
    next = checked
    if (!canSeedApprovalDefaults(checked)) return next
    chat.defaultsWritten = true
    if (deployment.defaultMode !== 'manual')
      next = await setApprovalMode(sessionId, deployment.defaultMode)
    for (const functionId of deployment.allowlist)
      next = await addAlwaysAllow(sessionId, functionId)
  } catch (err) {
    console.error('[approval-mode] defaults for new chats not applied', err)
    // Which of them the gate has taken, only the gate can say.
    if (chat.defaultsWritten) next = await getApprovalSettings(sessionId)
  }
  return next
}

/** A gate without the function keeps no modes. One that is gone has none either,
    nor one that starts again, but then there is a mode, and nobody knows it. */
async function whyNotRead(err: unknown): Promise<unknown> {
  if (!isFunctionNotFound(err)) return err
  const old = !keepsModes && (await approvalGateListed().catch(() => false))
  return old ? err : new ApprovalGateGone()
}

/** Read it afresh. Undefined from a gate that keeps none per chat; rejects
    when it can't be read. */
export async function readApprovalMode(
  sessionId: string,
): Promise<PermissionMode | undefined> {
  const chat = chatOf(sessionId)
  show(chat, { status: 'reading' })
  const mine = chat.last + 1
  const isLast = () => chat.last === mine
  // It goes on, but nobody is kept from picking a mode for longer.
  const slow = setTimeout(() => {
    if (chat.state.status === 'reading') show(chat, { status: 'unread' })
  }, GATE_ANSWERS_MS)
  try {
    let mode: PermissionMode | undefined
    await enqueue(sessionId, async () => {
      const settings = await readSettings(sessionId, chat).catch(
        async (err) => {
          throw await whyNotRead(err)
        },
      )
      mode = settings.mode
      return settings
    })
    return mode
  } catch (err) {
    if (isFunctionNotFound(err)) {
      if (isLast()) show(chat, { status: 'none' })
      return undefined
    }
    console.error('[approval-mode] the mode could not be read', err)
    chat.readError = err
    if (isLast()) show(chat, { status: 'unread' })
    throw err
  } finally {
    clearTimeout(slow)
  }
}

/** Shown at once. Rejects when the gate does not take it. */
export async function pickApprovalMode(
  sessionId: string,
  mode: PermissionMode,
): Promise<void> {
  const chat = chatOf(sessionId)
  const pick = ++chat.picks
  show(chat, {
    settings: { ...chat.state.settings, mode, mode_set_at: Date.now() },
    status: 'known',
    refused: undefined,
  })
  const mine = chat.last + 1
  try {
    await enqueue(sessionId, () => setApprovalMode(sessionId, mode))
    chat.picksSeen = pick
  } catch (err) {
    console.error('[approval-mode] the mode was not set', err)
    chat.failed = { pick, err }
    if (pick === chat.picks)
      show(chat, { refused: { mode, reason: errText(err) } })
    // Which mode holds now, only the gate can say. Until that is shown, a
    // message was still written for the mode that was picked.
    if (chat.last === mine) void readApprovalMode(sessionId).catch(() => {})
    void allDone(chat).then(() => {
      chat.picksSeen = Math.max(chat.picksSeen, pick)
    })
    throw err
  }
}

/** The person has read why the last pick was not taken. */
export function dismissRefusedPick(sessionId: string): void {
  show(chatOf(sessionId), { refused: undefined })
}

/** Change the chat's allowlist, shown at once as `shown` has it. */
export async function changeAllowlist(
  sessionId: string,
  shown: (settings: ApprovalSettings) => ApprovalSettings,
  change: () => Promise<ApprovalSettings>,
): Promise<void> {
  const chat = chatOf(sessionId)
  show(chat, { settings: shown(chat.state.settings) })
  const mine = chat.last + 1
  try {
    await enqueue(sessionId, change)
  } catch (err) {
    console.error('[approval-mode] the allowlist was not changed', err)
    if (chat.last === mine) void readApprovalMode(sessionId).catch(() => {})
  }
}

/**
 * Null when the mode that is shown is the one that holds. Otherwise done once
 * it does, whatever is still picked meanwhile. Rejects when the last pick was
 * not taken, the mode can't be read, or the gate takes too long.
 */
export function approvalModeSettled(sessionId: string): Promise<void> | null {
  const chat = chatOf(sessionId)
  const holds = chat.out === 0 && chat.state.status === 'known'
  if (holds && chat.viewers.size > 0) return null
  const firstPick = chat.picksSeen + 1
  return inTime(untilSettled(sessionId, chat, firstPick), GATE_ANSWERS_MS)
}

async function untilSettled(
  sessionId: string,
  chat: Chat,
  firstPick: number,
): Promise<void> {
  const afresh = chat.out === 0
  if (afresh) void readApprovalMode(sessionId).catch(() => {})
  await allDone(chat)
  if (!afresh) {
    // What was under way is older than the message: the gate may be back. The
    // first one that waits asks, and the others wait for the answer.
    if (chat.state.status === 'unread')
      void readApprovalMode(sessionId).catch(() => {})
    await allDone(chat)
  }
  const { failed } = chat
  if (failed && failed.pick >= firstPick && failed.pick === chat.picks)
    throw failed.err
  // Nothing goes out in a mode nobody knows, also when another message has it
  // read once more just now.
  const { status } = chat.state
  if (status !== 'known' && status !== 'none') throw chat.readError
}

async function allDone(chat: Chat): Promise<void> {
  while (chat.out > 0) await chat.queue
}

/** `work`, or an error when it takes longer. Only the waiting ends. */
export function inTime<T>(
  work: Promise<T>,
  ms: number,
  late = 'the approval gate does not answer',
): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(late)), ms)
    work.then(resolve, reject).finally(() => clearTimeout(timer))
  })
}

/** For a view that shows the chat. The first one has it read. */
export function watchApprovalState(
  sessionId: string,
  viewer: () => void,
): () => void {
  const chat = chatOf(sessionId)
  const first = chat.viewers.size === 0
  chat.viewers.add(viewer)
  if (first) void readApprovalMode(sessionId).catch(() => {})
  return () => {
    chat.viewers.delete(viewer)
    drop(sessionId, chat)
  }
}

/** What to show. Another device may have changed the mode while no view had
    the chat open, so an old answer doesn't count. */
export function approvalStateOf(sessionId: string): ApprovalState {
  const chat = chats.get(sessionId)
  return chat && chat.viewers.size > 0 ? chat.state : UNREAD
}

export function resetApprovalModesForTests(): void {
  chats.clear()
  keepsModes = false
}
