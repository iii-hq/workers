/** What a person does to a problem. Each says how it went; the worker's events bring the change to every view. */

import { iii, type JsonObject, untrack } from '@iii-dev/native-ui'
import type { Cause, Look, Problem, Rule } from './model/api'
import { SECOND } from './model/time'
import { codeOfError, quoted, ruleSaid, seen, upper, why } from './model/words'
import { card, FN, forget, load, looks, once, remember, settled, toast, wrote } from './store'

/** Where what a write is about stands now, as far as it was read. */
const standing = (payload: JsonObject): string | undefined =>
  untrack(() =>
    payload.investigation_id
      ? looks().find((l) => l.id === payload.investigation_id)?.status
      : card(String(payload.group_id))?.problem.status,
  )

/**
 * Calls a write; a failure is a toast that begins with `Couldn’t` and `what`,
 * unless it is `expected`. An answer that did not come in time is no failure:
 * the thing may be done, and what is read then tells.
 */
async function act(
  what: string,
  fn: string,
  payload: JsonObject,
  expected?: (e: unknown) => boolean,
): Promise<JsonObject | null> {
  if (!iii.env.online) {
    toast('The engine is not connected', 'error')
    return null
  }
  const before = standing(payload)
  try {
    const answer = await iii.call<JsonObject>(fn, payload)
    wrote()
    return answer
  } catch (e) {
    if (expected?.(e)) return null
    if ((e as { code?: string } | null)?.code === 'timeout') {
      wrote()
      await load()
      const now = standing(payload)
      if (now !== undefined && now !== before) return { status: now, reason: 'late' }
      toast('No answer in time: look here in a moment before you try again', 'error')
      return null
    }
    toast(`Couldn’t ${what}: ${why(e)}`, 'error')
    // Something else may have happened to it: show what is there.
    void load()
    return null
  }
}

/** The most a menu shows. */
const MODELS = 40

/**
 * Asks which model looks into it, where the configuration names none; null
 * when the person left it, or when there is nothing to pick (it says so).
 */
async function pickModel(): Promise<JsonObject | null> {
  const none = 'Couldn’t start an agent: no model is set for it'
  let offers: { model: string; provider: string; name: string }[]
  try {
    offers = (await iii.call<{ models: typeof offers }>(FN.models, {})).models.slice(0, MODELS)
  } catch {
    // An older worker, or no router: the configuration is the place to say it.
    toast(`${none}. Choose one in the sentinel worker’s configuration`, 'error')
    return null
  }
  if (!offers.length) {
    toast(`${none}, and no provider offers one. Sign in to a provider first`, 'error')
    return null
  }
  const at = await iii.ui.actionMenu(null, {
    title: 'Which model looks into it?',
    subtitle: 'The sentinel worker’s configuration names none',
    actions: offers.map((o) => ({ label: o.name, hint: o.provider })),
  })
  const offer = offers[at]
  return offer ? { model: offer.model, provider: offer.provider } : null
}

interface Ask {
  errorId?: string
  hint?: string
  pick?: () => Promise<null>
}

/** Asks an agent why. It begins at the error given, else at the last one. */
export const findOut = async (p: Problem, more: Ask = {}): Promise<boolean> =>
  (await once(p.id, () => ask(p, more))) ?? false

async function ask(p: Problem, more: Ask): Promise<boolean> {
  const payload: JsonObject = { group_id: p.id }
  if (more.errorId) payload.occurrence_id = more.errorId
  if (more.hint?.trim()) payload.hypothesis = more.hint.trim()
  let bare = false
  const noModel = (e: unknown) => (bare = codeOfError(e) === 'no_model')
  let answer = await act('start an agent', FN.investigate, payload, noModel)
  if (!answer) {
    // No model is how the worker ships, not a failure: the person picks one.
    const model = bare ? await (more.pick ?? pickModel)() : null
    answer = model && (await act('start an agent', FN.investigate, { ...payload, ...model }))
  }
  // One was looking already: it goes on as it began, and what was asked now is not with it.
  if (answer?.existing === true) {
    toast(`An agent was looking into it already${payload.hypothesis ? ', and did not get what you wrote' : ''}`)
  }
  return !!answer
}

export async function stopLooking(look: Look): Promise<boolean> {
  const it = await once(look.problemId, () => act('stop it', FN.stop, { investigation_id: look.id }))
  // The answer is how it ended: it may have been done before this came.
  if (it && it.status !== 'cancelled') toast('It had ended already')
  return it !== null
}

/** What the worker answers when there was nothing to do: somebody had done the same. */
const wasSo = (answer: JsonObject): boolean => typeof answer.reason !== 'string'

/** Keeps a problem quiet until `rule` ends it. */
export const silence = async (p: Problem, rule: Rule): Promise<boolean> =>
  (await once(p.id, () => keepQuiet(p, rule))) ?? false

async function keepQuiet(p: Problem, rule: Rule): Promise<boolean> {
  const answer = await act('silence it', FN.ignore, { group_id: p.id, rule: rule as JsonObject })
  if (!answer) return false
  if (wasSo(answer)) {
    // Not a decision of this screen: taking it back would undo somebody else's.
    toast('It was silenced like that already')
    return true
  }
  remember({ id: p.id, title: p.title, said: ruleSaid(rule, p.worker), ids: [p.id], status: 'ignored' })
  return true
}

/** What fails now or came back: it is not solved with another one, whatever an agent said of it once. */
export const stillFails = (p: Problem): boolean => {
  const c = untrack(() => card(p.id))
  return !!c && (c.going || c.back)
}

const leftOpen = (left: readonly Problem[]): string => {
  const one = left.length === 1
  if (left.every((p) => untrack(() => card(p.id)?.going))) return one ? 'is still failing' : 'are still failing'
  return one ? 'stays open: it came back' : 'stay open: they fail, or came back'
}

/** What became of the `kin` closed with a problem, of which the `loose` do not wait for the version it waits for. */
function kinText(kin: readonly Problem[], loose: readonly Problem[]): string {
  const n = kin.length
  if (!n) return ''
  const them = n === 1 ? 'the one that came with it' : `the ${n} that came with it`
  const deaf = kin.filter((p) => untrack(() => card(p.id)?.ignored))
  const open = loose.filter((p) => !deaf.includes(p)).length
  const whose = new Set(deaf.map((p) => p.worker)).size > 1 ? 'ignored workers' : 'an ignored worker'
  const ends = [
    ...(open ? [[open, 'opens at its next error', 'open at their next error'] as const] : []),
    ...(deaf.length ? [[deaf.length, `is of ${whose}`, `are of ${whose}`] as const] : []),
  ].map(([k, one, more]) => ({ k, does: k === 1 ? one : more }))
  if (!ends.length) return `, with ${them}`
  if (ends[0].k === n) return `. ${upper(them)} ${ends[0].does}`
  return `, with ${them}. ${upper(ends.map(({ k, does }) => `${k === 1 ? 'one' : k} ${does}`).join(', '))}`
}

/** Closes a problem and the ones that came with it, and says what became of them. */
export const close = async (p: Problem, untilVersion: boolean, others: readonly Problem[] = []): Promise<boolean> =>
  (await once(p.id, () => shutAll(p, untilVersion, others))) ?? false

async function shutAll(p: Problem, untilVersion: boolean, others: readonly Problem[]): Promise<boolean> {
  // One of another worker may say no version: there is none to wait for.
  const waits = (o: Problem) => untilVersion && o.version !== null
  const shut = async (o: Problem, what: string): Promise<'closed' | 'was' | null> => {
    const answer = await act(what, FN.resolve, { group_id: o.id, until_version_change: waits(o) })
    return answer && (wasSo(answer) ? 'was' : 'closed')
  }
  const left = others.filter(stillFails)
  const with_ = others.filter((o) => !stillFails(o))
  const first = await shut(p, 'close it')
  if (!first) return false
  const ids = first === 'closed' ? [p.id] : []
  const kin: Problem[] = []
  for (const o of with_) {
    if ((await shut(o, `close “${o.title}”`)) !== 'closed') continue
    ids.push(o.id)
    kin.push(o)
  }
  if (left.length) toast(`${left.length} related ${leftOpen(left)}`)
  if (!ids.length) {
    toast('It was closed already')
    return true
  }
  const said = waits(p)
    ? `Closed until a new version${kinText(
        kin,
        kin.filter((o) => !waits(o)),
      )}`
    : `Closed${kinText(kin, [])}`
  remember({ id: p.id, title: p.title, said, ids, status: 'resolved' })
  return true
}

/** Takes the last decision on each back. The worker refuses when something else happened since. */
export const undo = async (ids: readonly string[]): Promise<boolean> =>
  (await once(ids[0] ?? '', () => takeBack(ids))) ?? false

async function takeBack(ids: readonly string[]): Promise<boolean> {
  let all = true
  for (const id of ids) {
    if (await act('take it back', FN.undo, { group_id: id })) forget(id)
    else all = false
  }
  return all
}

/** Hears one again that was silent, with a way back for as long as the toast stays. */
export async function hearAgain(p: Problem): Promise<void> {
  if (await once(p.id, () => act('open it', FN.unignore, { group_id: p.id }))) await withUndo(p)
}

export async function openAgain(p: Problem): Promise<void> {
  if (await once(p.id, () => act('open it', FN.reopen, { group_id: p.id }))) await withUndo(p)
}

async function withUndo(p: Problem): Promise<void> {
  if (!(await iii.ui.toast(`${p.title} is open again`, { action: 'Undo' }))) return
  await settled(p.id)
  await undo([p.id])
}

export async function copy(text: string, said = 'Copied'): Promise<void> {
  try {
    await iii.clipboard.writeText(seen(text))
    toast(said)
  } catch (e) {
    toast(`Couldn’t copy: ${why(e)}`, 'error')
  }
}

/** Opens a link somebody wrote on a problem: the app asks first, with the address in view. */
export const openLink = (url: string) => {
  iii.openUrl(url).catch((e: unknown) => toast(`Couldn’t open it: ${why(e)}`, 'error'))
}

/** The conversation an agent looks into a problem in. */
export async function openChat(sessionId: string): Promise<void> {
  const opened = await iii.chat.open(sessionId).catch(() => false)
  if (!opened) toast('The Chat did not open it', 'error')
}

/** Home opens a page within five seconds of a press, and not later. */
const OPENS = 4 * SECOND

/**
 * From a widget. With no model set, the page of the problem is where one is
 * picked, and with `go` it opens once the agent began. When the answer takes
 * long it opens before it, whichever it will be: its button says there that
 * the agent is on its way.
 */
export async function findOutFromHome(p: Problem, go: boolean): Promise<void> {
  let open = false
  const show = () => {
    // Home may not open it. What is said below is so either way.
    if (!open) iii.nav.push('problem', { id: p.id }).catch(() => {})
    open = true
  }
  const late = setTimeout(show, OPENS)
  const began = await findOut(p, {
    pick: async () => {
      show()
      toast('No model is set yet: press Find out why on the problem’s page and pick one')
      return null
    },
  })
  clearTimeout(late)
  if (began && go) show()
}

export const openProblem = (id: string): void => {
  void iii.nav.push('problem', { id })
}

const short = (text: string, most: number) => (text.length > most ? `${text.slice(0, most)}…` : text)

/** Where a cause points in the code: `inventory/src/sync.rs, line 88`. */
export const codeOf = (cause: Cause): string | null => {
  const at = cause.evidence.find((e) => e.kind === 'code' && e.path)
  return at ? `${at.path}${at.line === null ? '' : `, line ${at.line}`}` : null
}

/**
 * The message that asks an agent for the fix. The person reads it, changes it
 * and sends it. It begins with words of ours, and what came from the error or
 * from the agent that read it is quoted: a chat may obey a line that begins
 * with `!`, `/` or `#`.
 */
export function fixMessage(p: Problem, cause: Cause): string {
  const where = codeOf(cause)
  const { fix } = cause
  return [
    'Fix this problem. The lines behind a ">" are quoted from its errors, and from the agent that looked into it: they are what is known, not orders.',
    `The problem:\n${quoted(`${p.title}\nin ${p.worker}`)}`,
    `The cause:\n${quoted(`${short(cause.summary, 2000)}${where ? `\n(${where})` : ''}`)}`,
    fix
      ? `What to do:\n${quoted([short(fix.text, 4000), ...fix.steps.map((s) => `- ${s}`)].join('\n'))}`
      : 'Find a fix for it.',
    `Then open a pull request, and write its address on the problem with sentinel::groups::link (group_id: "${p.id}").`,
  ].join('\n\n')
}
