/** What a person does to a problem. Each says how it went; the worker's events bring the change to every view. */

import { iii, type JsonObject } from '@iii-dev/native-ui'
import type { Cause, Look, Problem, Rule } from './model/api'
import { clockTime } from './model/time'
import { codeOfError, ruleSaid, why } from './model/words'
import { clock, FN, forget, load, once, remember, settled, toast, wrote } from './store'

/** Calls a write; a failure is a toast that begins with `Couldn’t` and `what`, unless it is `expected`. */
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
  try {
    const answer = await iii.call<JsonObject>(fn, payload)
    wrote()
    return answer
  } catch (e) {
    if (expected?.(e)) return null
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

/** From a widget, where its name may be cut and one touch is easy: what is stopped is said whole first. */
export async function stopFromHome(p: Problem, look: Look): Promise<void> {
  const sure = await iii.ui.confirm({
    title: 'Stop the agent?',
    message: `It has been looking into “${p.title}” in ${p.worker} since ${clockTime(clock(), look.startedAt).slice(0, 5)}. What it has not written down yet is lost.`,
    confirm: 'Stop it',
    destructive: true,
  })
  if (sure) await stopLooking(look)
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

/** Closes a problem and the ones that came with it, and says what became of them. */
export const close = async (p: Problem, untilVersion: boolean, others: readonly Problem[] = []): Promise<boolean> =>
  (await once(p.id, () => shutAll(p, untilVersion, others))) ?? false

async function shutAll(p: Problem, untilVersion: boolean, others: readonly Problem[]): Promise<boolean> {
  const shut = async (o: Problem, what: string): Promise<'closed' | 'was' | null> => {
    const answer = await act(what, FN.resolve, { group_id: o.id, until_version_change: untilVersion })
    return answer && (wasSo(answer) ? 'was' : 'closed')
  }
  const first = await shut(p, 'close it')
  if (!first) return false
  const ids = first === 'closed' ? [p.id] : []
  let kin = 0
  for (const o of others) {
    if ((await shut(o, `close “${o.title}”`)) !== 'closed') continue
    ids.push(o.id)
    kin++
  }
  if (!ids.length) {
    toast('It was closed already')
    return true
  }
  const until = untilVersion ? 'Closed until a new version' : 'Closed'
  const said = kin ? `${until}, with the ${kin === 1 ? 'one' : kin} that came with it` : until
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
    await iii.clipboard.writeText(text)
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

/** From a widget: with no model set, its page is where one is picked. */
export const findOutFromHome = (p: Problem): Promise<boolean> =>
  findOut(p, {
    pick: async () => {
      openProblem(p.id)
      toast('Press Find out why there and pick a model: none is set yet')
      return null
    },
  })

export const openProblem = (id: string): void => {
  void iii.nav.push('problem', { id })
}

const short = (text: string, most: number) => (text.length > most ? `${text.slice(0, most)}…` : text)

/** Where a cause points in the code: `inventory/src/sync.rs, line 88`. */
export const codeOf = (cause: Cause): string | null => {
  const at = cause.evidence.find((e) => e.kind === 'code' && e.path)
  return at ? `${at.path}${at.line === null ? '' : `, line ${at.line}`}` : null
}

/** The message that asks an agent for the fix. The person reads it, changes it and sends it. */
export function fixMessage(p: Problem, cause: Cause): string {
  const where = codeOf(cause)
  const steps = cause.fix?.steps.length ? cause.fix.steps.map((s) => `- ${s}`).join('\n') : ''
  return [
    `Fix "${p.title}" in ${p.worker}.`,
    `Cause: ${short(cause.summary, 2000)}${where ? ` (${where})` : ''}`,
    cause.fix ? ['Do:', short(cause.fix.text, 4000), steps].filter(Boolean).join('\n') : 'Find a fix for it.',
    `Then open a pull request, and write its address on the problem with sentinel::groups::link (group_id: "${p.id}").`,
  ].join('\n\n')
}
