/**
 * The words on the rows of the `harness::*` calls an agent makes. Read
 * loosely: the arguments may still be streaming in, and a shape nobody knows
 * only costs the words. The console words `harness::spawn`, `observe`,
 * `unobserve` and `submit_result` itself.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, type CallState, callState, failedEntries } from '@iii-dev/console-ui/row-words'
import { splitQuestion } from '../lib/ask'

type Fields = Record<string, unknown>
type Words = FunctionCallRowSummary | null
interface Call {
  input: Fields
  output: Fields
  state: CallState
  say: (forms: ActionForms, thing: string) => FunctionCallRowSummary
}

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const text = (value: unknown): string | undefined => (typeof value === 'string' && value.trim() ? value.trim() : undefined)

const ADD: ActionForms = ['add', 'adding', 'added']
const ASK: ActionForms = ['ask', 'asking', 'asked']
const LINK: ActionForms = ['link', 'linking', 'linked']
const LIST: ActionForms = ['list', 'listing', 'listed']
const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
const MAKE: ActionForms = ['make', 'making', 'made']
const REMOVE: ActionForms = ['remove', 'removing', 'removed']

/** What was asked: one question in its own words, several by their count. */
function asked(questions: unknown): string | undefined {
  const all = list(questions).flatMap((entry) => text(fields(entry).question) ?? [])
  if (all.length > 1) return `${all.length} questions`
  return all[0] && `“${splitQuestion(all[0]).lead}”`
}

/** An error can name an address: without its query, which may hold a key. */
const reasonOf = (error: unknown) =>
  text(error)?.replace(/(https?:\/\/)(?:[^\s/@]+@)?([^\s?#]+)(?:[?#]\S*)?/g, '$1$2') ?? 'no reason given'

/** The chat the answer is about. Its name is not in the answer. */
function aboutChat({ state, say }: Call, forms: ActionForms, thing: string, session: unknown): FunctionCallRowSummary {
  const id = text(session)
  return { ...say(forms, thing), ...(state === 'done' && id ? { link: { text: 'a chat', to: { session: id } } } : {}) }
}

/* ── accounts ───────────────────────────────────────────────────────── */

const FAMILIES: Record<string, string> = { 'claude-code': 'Claude Code', codex: 'Codex', antigravity: 'Antigravity' }

/** A read of several accounts can fail for some of them. */
function readAccounts({ state, say }: Call, thing: string, rows: { error?: unknown }[]): Words {
  const failure =
    state === 'done' ? failedEntries(rows.map(({ error }) => ({ success: error == null, error }))) : undefined
  if (!failure) return say(LOOK_UP, thing)
  return {
    title: actionTitle(failure.all ? 'failed' : state, LOOK_UP, thing),
    ...(failure.line ? { subtitle: failure.line } : {}),
    failed: true,
  }
}

function accountWords(functionId: string, call: Call): Words {
  const { input, output, state, say } = call
  const done = state === 'done'
  const id = text(input.harness)
  const family = id && (FAMILIES[id] ?? id)
  const account = text(input.account)
  const families = list(output.harnesses).map(fields)
  switch (functionId) {
    case 'harness::accounts::list':
      return readAccounts(call, family ? `the ${family} accounts` : 'the accounts', families)
    case 'harness::accounts::usage::read': {
      const usages = families.flatMap((entry) => list(entry.accounts).map((row) => fields(fields(row).usage)))
      // With an error and numbers, the numbers are the last good ones.
      const isOld = (usage: Fields) => usage.error != null && list(usage.windows).length > 0
      const words = readAccounts(
        call,
        `how much of ${family ?? 'each account'} is used`,
        usages.map((usage) => (isOld(usage) ? {} : usage)),
      )
      return words && !words.failed && usages.some(isOld)
        ? { ...words, subtitle: 'Some numbers are from earlier' }
        : words
    }
    case 'harness::accounts::pins':
      return say(LOOK_UP, 'what is tied to an account')
    case 'harness::accounts::set_default': {
      if (!family || !account) return null
      const role = `the default ${family} account`
      if (done && output.state === 'unchanged') return { title: `Found ${account} already ${role}` }
      if (done && output.state === 'waiting')
        return { title: `Chose ${account} as ${role}`, subtitle: 'It waits for agents that are still running' }
      const stops = state === 'waiting' && input.now === true ? ' and stop chats that still answer' : ''
      return say(MAKE, `${account} ${role}${stops}`)
    }
    case 'harness::accounts::remove': {
      if (!family || !account) return null
      const thing = `the ${family} account ${account}`
      return done && output.removed === false
        ? { title: `Found no ${family} account ${account} to remove` }
        : say(REMOVE, `${thing}${input.delete_files === true ? ' and its files' : ''}`)
    }
    case 'harness::accounts::sign_in::start': {
      if (!family) return null
      const forms: ActionForms = ['start signing in', 'starting to sign in', 'started signing in']
      const thing = account ? `to the ${family} account ${account}` : `to a new ${family} account`
      if (!done || output.state !== 'failed') return say(forms, thing)
      const reason = text(fields(output.problem).message)
      return { title: actionTitle('failed', forms, thing), ...(reason ? { subtitle: reason } : {}), failed: true }
    }
    default:
      return null
  }
}

/* ── the chat's own list ────────────────────────────────────────────── */

function todoWords({ input, output, state, say }: Call): Words {
  const { total, completed } = output
  const known = state === 'done' && typeof total === 'number' && typeof completed === 'number'
  if (!known) return Array.isArray(input.items) ? say(['update', 'updating', 'updated'], 'the to-do list') : null
  if (total === 0) return { title: 'Cleared the to-do list' }
  if (completed === total) return { title: 'Finished the to-do list', subtitle: `${completed} of ${total} done` }
  const now = list(output.in_progress).flatMap((label) => text(label) ?? [])
  return {
    title: 'Updated the to-do list',
    subtitle: [`${completed} of ${total} done`, ...(now.length > 0 ? [`now: ${now.join(', ')}`] : [])].join(' · '),
  }
}

/* ── every call ─────────────────────────────────────────────────────── */

type Wording = (call: Call) => Words

const WORDS: Record<string, Wording> = {
  // The call ends when the card is up: the answer comes as a message later,
  // so the row cannot say whether there is one.
  'harness::ask': ({ input, output, say }) => {
    const thing = asked(output.questions) ?? asked(input.questions)
    return thing ? say(ASK, thing) : null
  },
  'harness::ask::list': ({ input, say }) => {
    const state = text(input.state)
    return say(LIST, state ? `${state} questions` : 'the questions asked')
  },
  'harness::ask::withdraw': ({ output, say }) => {
    const what = asked(output.questions)
    return say(['take back', 'taking back', 'took back'], what?.startsWith('“') ? `the question ${what}` : (what ?? 'a question'))
  },
  'harness::todo': todoWords,
  'harness::status': (call) => {
    const { output, state } = call
    // It answers `null` for a chat without a turn.
    if (state === 'done' && !text(output.status)) return null
    const words = aboutChat(call, ['check on', 'checking on', 'checked on'], 'a chat', output.session_id)
    return state === 'done' && output.status === 'failed'
      ? { ...words, subtitle: `It failed: ${reasonOf(output.result_error)}`, failed: true }
      : words
  },
  'harness::metrics': (call) =>
    call.state === 'done' && Array.isArray(call.output.by_session) && call.output.by_session.length === 0
      ? { title: 'Found no chat to look up' }
      : aboutChat(call, LOOK_UP, 'what a chat used', call.output.root_session_id),
  'harness::session-tree': (call) =>
    call.state === 'done' && Array.isArray(call.output.sessions) && call.output.sessions.length === 0
      ? { title: 'Found no chat to look up' }
      : aboutChat(call, LOOK_UP, 'the sub-agents of a chat', call.output.root_session_id),
  // Without the version it answers the older list of saved folders.
  'harness::projects::list': ({ input, say }) => say(LIST, input.version === 2 ? 'projects' : 'saved folders'),
  'harness::observers::list': ({ say }) => say(LIST, 'observers'),
  'harness::observers::dispose': ({ output, state, say }) =>
    state === 'done' && output.removed === false
      ? { title: 'Found no observer to remove', subtitle: 'There is none with that id' }
      : say(REMOVE, 'an observer'),
  // The worker does not check that the card exists, so there is no link.
  'harness::link-card': ({ input, say }) => {
    const ticket = text(input.ticket)
    return ticket ? say(LINK, `this chat to the card ${ticket}`) : null
  },
  'harness::agent::extend': ({ input, output, state, say }) => {
    const profile = text(input.profile)
    if (!profile) return null
    return state === 'done' && output.extended === false
      ? { title: `Found the agent profile ${profile} already added` }
      : say(ADD, `the agent profile ${profile}`)
  },
}
for (const id of ['list', 'usage::read', 'pins', 'set_default', 'remove', 'sign_in::start']) {
  const functionId = `harness::accounts::${id}`
  WORDS[functionId] = (call) => accountWords(functionId, call)
}

export const hasWords = (functionId: string): boolean => Object.hasOwn(WORDS, functionId)

export function harnessRowSummary(message: FunctionCallMessage): Words {
  if (!hasWords(message.functionId)) return null
  const state = callState(message)
  return WORDS[message.functionId]({
    input: fields(message.input),
    output: fields(unwrapEnvelope(message.output)),
    state,
    say: (forms, thing) => ({ title: actionTitle(state, forms, thing) }),
  })
}
