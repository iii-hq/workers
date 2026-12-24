/**
 * The words on the row of a `directory::*` call: which skill, agent, prompt or
 * worker it was, in the tense of the call. Read loosely: the arguments may
 * still be streaming in, and a shape nobody knows only costs the words.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { type ActionForms, type CallState, callState } from '@iii-dev/console-ui/row-words'
import { unwrapEnvelope } from '../lib/envelope'
import { discoverCapabilities } from '../search/search'
import { kitWords } from './kit-words'
import {
  CREATE,
  DELETE,
  EDIT,
  type Fields,
  fields,
  LIST,
  list,
  listed,
  LOOK_UP,
  openIn,
  plural,
  READ,
  SEARCH,
  say,
  text,
  withReason,
  type Words,
} from './words-shared'

const DOWNLOAD: ActionForms = ['download', 'downloading', 'downloaded']

/** The calls that have words but no view: the renderer of the views must not claim them. */
export const WORDS_ONLY_IDS: ReadonlySet<string> = new Set([
  'directory::skills::delete',
  'directory::system-prompts::delete',
  'directory::agents::delete',
  'directory::kits::get',
  'directory::kits::plan',
  'directory::kits::discard',
  'directory::kits::ignore',
  'directory::kits::diff',
  'directory::registry::kits::list',
  'directory::registry::kits::info',
  'directory::engine::functions::info',
])

function skillWords(state: CallState, forms: ActionForms, input: Fields, output: Fields): Words {
  const id = text(output.id) ?? text(input.id)
  if (!id) return null
  const link = { text: id, to: openIn({ collection: 'skills', key: output.id ?? input.id }) }
  return say(state, forms, `the skill ${id}`, forms === DELETE ? undefined : link)
}

function agentWords(state: CallState, forms: ActionForms, input: Fields, output: Fields): Words {
  const id = text(output.id) ?? text(input.id)
  if (!id) return null
  const name = text(output.name) ?? id
  const link = { text: name, to: openIn({ collection: 'agents', key: output.id ?? input.id }) }
  return say(state, forms, `the agent ${name}`, forms === DELETE ? undefined : link)
}

/** The functions an agent starts with: `Added coder::tree to reviewer`. */
function agentFunctionWords(state: CallState, adding: boolean, input: Fields, output: Fields): Words {
  const agent = text(input.id)
  if (!agent) return null
  const link = { text: agent, to: openIn({ collection: 'agents', key: input.id }) }
  if (state === 'done' && output.unchanged === true) {
    return {
      title: `Changed nothing on ${agent}`,
      subtitle: adding ? 'It has these functions already' : 'These functions are not in its own list',
      link,
    }
  }
  const changed = list(adding ? output.added : output.removed)
  const ids = changed.length > 0 ? changed : list(input.functions)
  if (ids.length === 0) return null
  const what = (ids.length === 1 && text(ids[0])) || plural(ids.length, 'function')
  return adding
    ? say(state, ['add', 'adding', 'added'], `${what} to ${agent}`, link)
    : say(state, ['remove', 'removing', 'removed'], `${what} from ${agent}`, link)
}

/** `github.com/acme/skills`: an address without its sign-in and its query. */
function shownRepo(repo: string): string {
  return repo
    .replace(/[?#].*$/s, '')
    .replace(/^\w+:\/\//, '')
    .replace(/^[^/]*@/, '')
    .replace(/\.git$/, '')
}

/** A worker brings agents and system prompts too: an agent is more than a text. */
function contents(state: CallState, output: Fields): string {
  if (state === 'waiting') return 'the skills, agents and system prompts'
  const kinds = [
    ['skills', output.skills_written],
    ['agents', output.agents_written],
    ['system prompts', output.system_prompts_written],
  ] as const
  const named = kinds.flatMap(([kind, names]) => (list(names).length > 0 ? [kind] : []))
  return `the ${named.length > 0 ? named.join(' and ') : 'skills'}`
}

function downloadWords(state: CallState, input: Fields, output: Fields): Words {
  const worker = text(input.worker)
  const skill = text(input.skill)
  // Before it is cut short: the sign-in of a long address ends behind the cut.
  const repo = typeof input.repo === 'string' ? text(shownRepo(input.repo.trim())) : undefined
  const what = worker
    ? `${contents(state, output)} of ${worker}`
    : skill && repo
      ? `the skill ${skill} from ${repo}`
      : null
  if (!what) return null
  const written = [output.skills_written, output.system_prompts_written, output.agents_written]
  const wroteNothing = written.every((names) => Array.isArray(names) && names.length === 0)
  // An agent somebody made or edited here is not overwritten.
  const kept = state === 'done' ? list(output.agents_skipped).length : 0
  return {
    ...(state === 'done' && wroteNothing
      ? { title: `Found nothing to download in ${what}` }
      : say(state, DOWNLOAD, what)),
    ...(kept > 0 ? { subtitle: `Left ${plural(kept, 'agent')} unchanged` } : {}),
  }
}

function registryWords(state: CallState, noun: string, rows: unknown, input: Fields): FunctionCallRowSummary {
  const search = text(input.search)
  if (!search) return say(state, LIST, `${noun}s in the registry`)
  // One page of many, so there is no number to give.
  return state === 'done' && Array.isArray(rows) && rows.length === 0
    ? { title: `Found no ${noun}s in the registry for “${search}”` }
    : say(state, SEARCH, `the registry for “${search}”`)
}

function searchWords(message: FunctionCallMessage, state: CallState, output: Fields): Words {
  const [first, ...more] = discoverCapabilities(unwrapEnvelope(message.input))
  const need = text(first)
  if (!need) return null
  const about = `“${need}”${more.length > 0 ? ` and ${more.length} more` : ''}`
  const nothing =
    Array.isArray(output.workers) &&
    [output.workers, output.installable, output.skills, output.observers].every((found) => list(found).length === 0)
  return state === 'done' && nothing
    ? { title: `Found no functions for ${about}` }
    : say(state, SEARCH, `functions for ${about}`)
}

function wordsFor(message: FunctionCallMessage): Words {
  const input = fields(unwrapEnvelope(message.input))
  const output = fields(unwrapEnvelope(message.output))
  const state = callState(message)
  const prompt = text(input.name)
  const promptWords = (forms: ActionForms) => (prompt ? say(state, forms, `the system prompt ${prompt}`) : null)
  switch (message.functionId) {
    case 'directory::search_functions':
      return searchWords(message, state, output)
    case 'directory::skills::list': {
      const search = text(input.search)
      const worker = text(input.prefix)
      const noun = text(input.type) ? 'matching skill' : 'skill'
      const none = state === 'done' && Array.isArray(output.skills) && output.skills.length === 0
      if (!worker || search) return listed(state, noun, output.skills, search)
      return none ? { title: `Found no ${noun}s under ${worker}` } : say(state, LIST, `the ${noun}s under ${worker}`)
    }
    case 'directory::skills::index':
      return say(state, READ, 'the overview of the skills')
    case 'directory::skills::get':
      return skillWords(state, READ, input, output)
    case 'directory::skills::create':
      return skillWords(state, CREATE, input, output)
    case 'directory::skills::update':
      return skillWords(state, EDIT, input, output)
    case 'directory::skills::delete':
      return skillWords(state, DELETE, input, output)
    case 'directory::skills::download':
    case 'directory::skills::download_from_registry':
    case 'directory::skills::download_from_repo':
      return downloadWords(state, input, output)
    case 'directory::system-prompts::list':
      return listed(state, 'system prompt', output.prompts)
    case 'directory::system-prompts::get':
      return promptWords(READ)
    case 'directory::system-prompts::create':
      return promptWords(CREATE)
    case 'directory::system-prompts::update':
      return promptWords(EDIT)
    case 'directory::system-prompts::delete':
      return promptWords(DELETE)
    case 'directory::agents::list':
      return listed(state, 'agent', output.agents)
    case 'directory::agents::get':
      return agentWords(state, READ, input, output)
    case 'directory::agents::create':
      return agentWords(state, CREATE, input, output)
    case 'directory::agents::update':
      return agentWords(state, EDIT, input, output)
    case 'directory::agents::delete':
      return agentWords(state, DELETE, input, output)
    case 'directory::agents::functions::add':
      return agentFunctionWords(state, true, input, output)
    case 'directory::agents::functions::remove':
      return agentFunctionWords(state, false, input, output)
    case 'directory::registry::workers::list':
      return registryWords(state, 'worker', output.workers, input)
    case 'directory::registry::workers::info':
      return prompt ? say(state, LOOK_UP, `the worker ${prompt} in the registry`) : null
    case 'directory::registry::kits::list':
      return registryWords(state, 'kit', output.kits, input)
    case 'directory::registry::kits::info': {
      const kit = text(input.kit)
      return kit ? say(state, LOOK_UP, `the kit ${kit} in the registry`) : null
    }
    case 'directory::engine::functions::info': {
      const id = text(input.function_id)
      return id ? say(state, LOOK_UP, `the function ${id}`) : null
    }
    default:
      return kitWords(message)
  }
}

export function directoryRowSummary(message: FunctionCallMessage): Words {
  return withReason(message, wordsFor(message))
}
