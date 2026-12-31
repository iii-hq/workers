import type { Host } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { isLaunching, markAsked, markChatBeside, markFolderNote, setLaunch } from './asked'
import { hubOf, isTransportError } from './hub'
import {
  activeSameKind,
  autoMessage,
  fixingThis,
  fixMessage,
  followUp,
  HANDOFF_POINTER,
  handoffMessage,
  hasAgentContext,
  type ImportChoice,
  importMessage,
  isFailedDeploy,
  pullRequestMessage,
  scopedMessage,
  unsent,
  usablePr,
  workerError,
} from './model'
import type { AutoMode, ChatContext, Deploy, HandoffKind, HandoffResult, Reach, ReachResult, Status } from './types'

/**
 * How far the hand-off's agent may go. `production` takes two calls: the worker changes nothing in the first and answers
 * `confirm`, and it wants that back from this same connection, within a minute and once. What only calls (a queue, a
 * schedule) never has the answer.
 */
export async function setReach(host: Host, handoffId: string, reach: Reach): Promise<ReachResult> {
  const first = await host.iii.call<ReachResult>('iii-cloud::handoff::reach', { handoff_id: handoffId, reach })
  return first.confirm ? sendBack(host, handoffId, first.confirm) : first
}

/** The second call: any answer that has `confirm` (`handoff`, `handoff::reach`, `handoff::bind`) is answered with it. */
const sendBack = (host: Host, handoffId: string, confirm: string) =>
  host.iii.call<ReachResult>('iii-cloud::handoff::reach', { handoff_id: handoffId, reach: 'production', confirm })

/** The console's own connection was gone when the answer came: the call may have arrived. */
const wasAway = (e: unknown) => (e as { connectionLost?: unknown } | null)?.connectionLost === true

/** Says why a hand-off didn't go. After a lost connection: to look first, at what is read again for it. */
function refuse(host: Host, e: unknown) {
  if (!wasAway(e)) {
    setLaunch({ kind: 'refused', error: workerError(e, errorCode(e), errorMessage(e)) })
    return
  }
  // Without its code, TIMEOUT, whose words are "wait a moment, then try again".
  setLaunch({ kind: 'refused', error: workerError(e, undefined, errorMessage(e)), lost: true })
  void hubOf(host).refresh(false)
}

/**
 * Hands the work to the agent. The message is one plain sentence the person might have typed:
 * the worker registers the hand-off first (`iii-cloud::handoff`) and its marker leads the text;
 * every detail (problems, fixes, paths) is in `iii-cloud::status` and the skill. `text` replaces
 * the sentence: a request about the hand-off the agent may already be on, which the worker delivers to it.
 */
export async function handOff(
  host: Host,
  status: Status,
  kind: HandoffKind,
  deploy?: Deploy,
  choice?: ImportChoice,
  text?: string,
  /** `candidate`: an import for the folder Setup is adding, not the project in use. */
  more: {
    candidate?: boolean
    /** The page started it, not a click: it never opens, selects or focuses a chat, only places it beside the page. */
    auto?: boolean /** Call the worker even when a hand-off of this kind exists: it sends the open problems into that chat. */
    call?: boolean
    /** Only these items (`Problem.id`s, `local_run`): one fix of the person's choice, not all. Always calls the worker. */
    problems?: string[]
    /** For `auto`: what the person chose. */
    mode?: AutoMode
    /** Where the person is (the item they pressed it on): the worker says it to the agent. */
    context?: ChatContext
    /** How far the person lets it go. */
    reach?: Reach
  } = {},
): Promise<boolean> {
  if (!hasAgentContext(status)) return false
  const compose = host.chat?.compose
  if (!compose) return false
  // One launch at a time, and never a second session for a hand-off the agent is already on.
  if (isLaunching()) return false
  // The same hand-off is open: its chat. A deploy fix of another deployment is a new request, sent on.
  if (
    !text &&
    !more.call &&
    !more.problems?.length &&
    activeSameKind(status, kind) &&
    (kind !== 'deploy_fix' || !deploy || fixingThis(status, deploy))
  ) {
    if (!more.auto) openAgentChat(host, status)
    return true
  }
  // The pull request this asks for is open for the checked commit: the step is done, nothing is sent.
  if (!text && kind === 'pull_request' && usablePr(status)) return true
  const sentence =
    text ??
    (kind === 'deploy_fix' && deploy
      ? fixMessage(deploy, status)
      : kind === 'auto'
        ? autoMessage(status, more.mode ?? 'test')
        : kind === 'import'
          ? importMessage(status, choice)
          : kind === 'pull_request'
            ? pullRequestMessage(status)
            : more.problems?.length
              ? scopedMessage(status, more.problems)
              : handoffMessage(status))
  const plain = [sentence, HANDOFF_POINTER].join('\n')
  setLaunch({ kind: 'launching' })
  let made: HandoffResult | undefined
  try {
    // The worker tries to deliver to the agent's own chat first: when it does, no new chat is opened.
    made = await host.iii.call<HandoffResult>('iii-cloud::handoff', {
      kind,
      // A hand-off of this kind is open: the worker's own continue is the one message, so no text goes with it.
      ...(more.call && activeSameKind(status, kind) ? {} : { text: plain }),
      ...(status.check ? { check_id: status.check.id } : {}),
      ...(deploy ? { deployment_id: deploy.id } : {}),
      ...(more.candidate ? { candidate: true } : {}),
      ...(more.problems?.length ? { problem_ids: more.problems } : {}),
      ...(kind === 'auto' && more.mode ? { mode: more.mode } : {}),
      ...(more.context ? { context: more.context } : {}),
      ...(more.reach ? { reach: more.reach } : {}),
      // A click leaves the message in the chat for the person to send (they may change the model first). A fix of the
      // items they pressed it on is sent at once: the worker starts its chat on their model, under the fix's policy.
      // The automatic one sends only in a chat of its own: elsewhere its message waits for the person too.
      ...((more.auto && ownFolder(host, status)) || more.problems?.length ? {} : { draft: true }),
    })
  } catch (e) {
    // An older worker has no hand-off function, and a timeout or a lost connection may have come after the worker
    // registered it: the message still goes. Any other answer is a refusal: say it, open no chat.
    // Not when the console itself was away: a chat started from here could put a second agent on the problem.
    if (wasAway(e) || (!isMissingFunction(e) && !isTransportError(workerError(e, errorCode(e), errorMessage(e))))) {
      refuse(host, e)
      return false
    }
  }
  if (status.check) {
    markAsked(status.check.id)
  }
  // The person's yes to production, sent back once the hand-off's chat is known. Refused, the agent still prepares.
  const id = made?.id
  const confirm = made?.confirm
  const answerBack = async (word = confirm) => {
    if (!id || !word) return true
    try {
      await sendBack(host, id, word)
      return true
    } catch (e) {
      refuse(host, e)
      return false
    }
  }
  if (made?.session_id && !(await answerBack())) return true
  // "Fix with your agent" is the person asking again.
  hubOf(host).markStopped(status.project?.environment?.id ?? '', false)
  // The agent has a real question open (also for a new hand-off, when the previous chat has one): nothing was
  // delivered, the person answers it first, and the page's own text goes into no chat.
  // The worker names the asking hand-off's own session; an older answer names none, and then the launch path below
  // runs as for a new hand-off, so none is left without a chat.
  if (made?.asks && made.session_id) {
    if (!more.auto) openChatFor(host, made.session_id)
    setLaunch({ kind: 'asks', check: status.check?.id })
    return true
  }
  // A hand-off the worker already had open delivers its own text: never start a second chat.
  // Reused with no chat and nothing sent (a "try again" inside the first 90 s): the page starts the chat below.
  if (made?.reused && (made.session_id || made.sent === true || made.delivered === true)) {
    if (made.session_id && !more.auto) openChatFor(host, made.session_id)
    // `sent: false`: the chat is open but nothing was put in it: the person tells it.
    const check = status.check?.id
    // Something went into the chat when the worker sent the open problems (`sent`) or delivered the page's text
    // (`delivered`); "tell it" only when nothing did.
    const went = made.sent === true || made.delivered === true
    setLaunch(
      made.asks
        ? { kind: 'asks', check }
        : went
          ? { kind: 'sent', check }
          : made.sent === false
            ? { kind: 'told', check }
            : made.session_id
              ? { kind: 'sent', check }
              : { kind: 'waiting', check },
    )
    return true
  }
  if (made?.delivered && made.session_id) {
    if (!more.auto) openChatFor(host, made.session_id)
    setLaunch({ kind: 'sent' })
    return true
  }
  // The agent is mid-run on something else: the worker turns this into a follow-up in its session.
  if (followUp(status, kind)) {
    setLaunch({ kind: 'waiting', check: status.check?.id })
    return true
  }
  const marked = [made?.marker, plain].filter(Boolean).join('\n')
  // A retry is the person's click: never the automatic one.
  const retry = () => void handOff(host, status, kind, deploy, choice, text, { ...more, auto: false })
  try {
    const ok = await launchChat(host, status, marked, sentence, !!more.auto, id, answerBack)
    setLaunch(ok ? { kind: 'started' } : { kind: 'error', retry })
  } catch {
    setLaunch({ kind: 'error', retry })
  }
  return true
}

/**
 * What the person asks about where they are: `ask` explains from what is known, `investigate` reads the code and the
 * logs too; neither changes anything (the worker sends it under a read-only function policy, into the journey's chat
 * or a chat it starts). With no intent the worker reads the words, and only words that say to fix start a fix, of
 * `context`. If no model is available, the person can choose one and retry through the worker.
 */
export async function askAgent(
  host: Host,
  status: Status,
  text: string,
  /** None: the worker reads the words (and words that say "fix" start a fix of `context`). */
  intent: 'ask' | 'investigate' | undefined,
  context: ChatContext,
): Promise<boolean> {
  if (!hasAgentContext(status)) return false
  if (isLaunching()) return false
  setLaunch({ kind: 'launching' })
  let made: HandoffResult
  try {
    made = await host.iii.call<HandoffResult>('iii-cloud::handoff', {
      kind: 'ask',
      text,
      context,
      ...(intent ? { intent } : {}),
    })
  } catch (e) {
    refuse(host, e)
    return false
  }
  const check = status.check?.id
  // Only what reached the agent counts: anything else leaves the person's words where they wrote them, and says why.
  if (made.delivered === true || made.sent === true) {
    setLaunch({ kind: 'sent', check })
    return true
  }
  if (made.asks) {
    if (made.session_id) openChatFor(host, made.session_id)
    setLaunch({ kind: 'asks', check })
  } else if (made.session_id) {
    setLaunch({
      kind: 'refused',
      error: {
        code: 'NOT_SENT',
        message: "Your agent's chat didn't take the message. Try again, or open the full chat.",
      },
    })
  } else {
    // No chat to start it in: never the console's own send, which would run it outside the read-only policy.
    setLaunch({ kind: 'model', retry: () => void askAgent(host, status, text, intent, context) })
  }
  return false
}

/** The engine's answer for a function no worker registers (an older iii-cloud has no `handoff`). */
const isMissingFunction = (e: unknown) => {
  const { code, message } = (e ?? {}) as { code?: string; message?: string }
  return /function_not_found/i.test(code ?? '') || /function[^.]*not found|not found[^.]*function/i.test(message ?? '')
}

/** The chat each hand-off's message waits in, unsent (this tab's memory): "Open chat" brings it back. */
const drafts = new Map<string, string>()

/** The folder a chat of the hand-off's own goes to; null where the console can't open one and move it. */
const ownFolder = (host: Host, status: Status) =>
  host.chat?.openDraft && host.chat.requestWorkingDirectoryChange ? workFolder(status) : null

/**
 * Starts the chat; false when the console could not take it (never silent). A click only puts the message in the
 * chat, for the person to send once they have chosen the model; the automatic hand-off sends it where the chat is its
 * own and in the project.
 */
async function launchChat(
  host: Host,
  status: Status,
  text: string,
  title: string,
  auto = false,
  handoffId?: string,
  /** Told once the chat has its name, with what `bind` answered. */
  named: (confirm?: string) => Promise<unknown> = async () => undefined,
): Promise<boolean> {
  const compose = host.chat?.compose
  if (!compose) return false
  const folder = ownFolder(host, status)
  const chat = host.chat as NonNullable<Host['chat']>
  const refused = (r: unknown) => r === 'ambiguous' || r === 'unavailable'
  // An automatic hand-off never takes the person's place: the console focuses the composer on every compose,
  // so the focus goes back to where it was (only when it moved).
  const held = auto ? document.activeElement : null
  const restore = () => {
    if (held instanceof HTMLElement && document.activeElement !== held) held.focus()
  }
  if (chat.openDraft && folder) {
    // (a) a draft chat, moved into the worktree: a click's holds the message, the automatic one's is sent
    const id = chat.openDraft({ text: auto ? '' : text, title }, { show: !auto })
    if (typeof id === 'string' && id) {
      if (!auto && handoffId) drafts.set(handoffId, id)
      // The worker follows this chat by its id from its first send, and looks for no marker (an older worker has no bind).
      if (handoffId)
        void host.iii
          .call<{ confirm?: string }>('iii-cloud::handoff::bind', { handoff_id: handoffId, session_id: id })
          .catch(() => undefined)
          .then((bound) => named(bound?.confirm))
      // Automatic: the chat goes beside this page, which keeps the person's place.
      if (auto) {
        host.panels?.openScreen?.({ screen: `chat:${id}`, relativeTo: 'ext:iii-cloud' })
        markChatBeside()
      }
      // The new chat mounts a moment after the draft opens: until it does, the console refuses the folder move
      // (false) and the message ('unavailable'). Each is asked again every 100 ms, for up to 5 s; the move first, so
      // the message starts the agent in its copy, not in the console's folder.
      const again = async <T>(ask: () => T | Promise<T>, done: (r: T) => boolean): Promise<T> => {
        let r = await ask()
        restore()
        for (let i = 0; !done(r) && i < 50; i++) {
          await new Promise((ok) => setTimeout(ok, 100))
          r = await ask()
          restore()
        }
        return r
      }
      const moved = await again(
        () => chat.requestWorkingDirectoryChange?.({ sessionId: id, path: folder }),
        (r) => r === true,
      )
      if (!moved && status.check) markFolderNote(status.check.id)
      if (!auto) return true
      // Not moved: the message waits in the chat beside the page, never sent from the console's folder, where the
      // agent cannot reach the project. The person moves the chat (the folder note says so) and sends it.
      const sent = await again(
        () => compose({ sessionId: id, text, submit: moved }),
        (r) => r !== 'unavailable',
      )
      return !refused(sent)
    }
  }
  // (b) the chat in front of the person, wherever it is: about anything, so it is never sent there by itself. Whether
  // the console would is its own matter (an older one does), and the page couldn't tell.
  void named()
  const left = await compose({ text, beside: 'ext:iii-cloud' })
  restore()
  if (auto && !refused(left)) markChatBeside()
  return !refused(left)
}

/** Where the agent works: the worktree, or the checkout when there is none. */
export function workFolder(s: Status): string | null {
  const p = s.project
  if (!p) return null
  return p.workspace && p.workspace.mode !== 'checkout' ? p.workspace.path : p.path
}

export const canOpenChat = (host: Host) =>
  !!(host.chat?.openConversation || host.panels?.openScreen || host.chat?.selectConversation)

/**
 * Brings a session's chat forward beside the page, without a second pane: `openScreen` takes the column that already
 * shows a session chat next to the page, else places one there (the page stays); a console without it opens the
 * conversation in its own pane, and one with neither selects it.
 */
export function openChatFor(host: Host, sessionId: string): boolean {
  const chat = host.chat
  try {
    if (host.panels?.openScreen)
      host.panels.openScreen({ screen: `chat:${sessionId}`, relativeTo: 'ext:iii-cloud', reuseBeside: true })
    else if (chat?.openConversation) chat.openConversation(sessionId)
    else if (chat?.selectConversation) chat.selectConversation(sessionId)
    else return false
    return true
  } catch {
    return false
  }
}

/** The agent's chat: its session, else the chat its message waits in to be sent (when this tab opened it). */
export const chatOf = (a: { handoff_id: string; session_id?: string | null } | null | undefined) =>
  a ? (a.session_id ?? drafts.get(a.handoff_id) ?? null) : null

/** Brings the agent's chat forward (when the console can and the hand-off has a chat). */
export function openAgentChat(host: Host, status: Status): boolean {
  const id = chatOf(status.agent)
  return id ? openChatFor(host, id) : false
}

/** The hand-off's message waits in a draft chat this tab doesn't know (it reloaded or switched tab before sending). */
export const lostDraft = (s: Status) => unsent(s.agent) && !chatOf(s.agent)

/** What the current hand-off is about: its kind, the deployment it names (deploy fix) and the way it was chosen (auto). */
export function handoffTarget(status: Status): { kind: HandoffKind; deploy?: Deploy; more: { mode?: AutoMode } } {
  const brief = status.handoff_brief
  const kind = status.agent?.kind ?? brief?.kind ?? 'ready'
  const named = brief?.kind === 'deploy_fix' ? brief.deploy?.id : undefined
  // The deployment the brief names, else the environment's newest failed one (an older worker's brief names none).
  const envId = status.project?.environment?.id
  const deploy =
    kind === 'deploy_fix'
      ? named
        ? status.deploys.find((d) => d.id === named)
        : status.deploys.find((d) => d.environment_id === envId && isFailedDeploy(d))
      : undefined
  return { kind, deploy, more: kind === 'auto' && brief?.auto?.mode ? { mode: brief.auto.mode } : {} }
}

/** A lost draft: the worker returns the same hand-off and the page opens a new draft chat for it. */
export function reopenDraft(host: Host, status: Status): Promise<boolean> {
  const { kind, deploy, more } = handoffTarget(status)
  return handOff(host, status, kind, deploy, undefined, undefined, { ...more, call: true })
}
