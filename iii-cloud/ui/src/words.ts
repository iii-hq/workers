/**
 * The words on the row of an `iii-cloud::*` call. What an answer says counts,
 * not that there is one: a deployment can come back failed, held or on its
 * way. Read loosely, since the arguments may still be streaming in.
 */

import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { type ActionForms, actionTitle, callState, namedFiles } from '@iii-dev/console-ui/row-words'
import { deployWords, type Fields, fields, place, text, type Words } from './deployWords'
import { planLine, runLine, sha7, unwrapDetails } from './model'
import { proposeRoute } from './ProposeCard'
import type { Check, Proposal } from './types'

const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])

/** A variable's name. Anything else in that field may be a value pasted there by mistake. */
const variable = (v: unknown): string | undefined => {
  const name = text(v)
  return name && /^[A-Z_][A-Z0-9_]*$/.test(name) ? name : undefined
}

const CHECK: ActionForms = ['check', 'checking', 'checked']
const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
const READ: ActionForms = ['read', 'reading', 'read']

export function cloudRowSummary(message: FunctionCallMessage): Words {
  const input = fields(message.input)
  const state = callState(message)
  // Only an answer that came back whole says anything.
  const out = state === 'done' ? unwrapDetails(message.output) : null
  const say = (forms: ActionForms, thing?: string) => ({ title: actionTitle(state, forms, thing) })

  switch (message.functionId) {
    case 'iii-cloud::connect':
      return connectWords(out) ?? say(['sign in', 'signing in', 'asked to sign in'], 'to iii cloud')
    case 'iii-cloud::check':
      return (
        (out && checkWords(out, input.push === true)) ??
        // A push is more than a look: it is named before it is allowed.
        say(
          input.push === true ? ['push and check', 'pushing and checking', 'pushed and checked'] : CHECK,
          'the project for iii cloud',
        )
      )
    case 'iii-cloud::check::get': {
      const commit = sha7(text(out?.commit))
      const env = text(out?.environment_id)
      const words = say(LOOK_UP, commit ? `the check of ${commit}` : 'a check')
      return commit && env ? { ...words, ...place(commit, { at: 'deploy', env }) } : words
    }
    case 'iii-cloud::check::read': {
      const left = namedFiles([input.left])
      return say(READ, left ? `${left.thing}, which a check left` : 'the log of a check')
    }
    case 'iii-cloud::secret':
      return secretWords(input, out, say)
    case 'iii-cloud::propose':
      return proposeWords(input, out, say)
    case 'iii-cloud::deploy':
    case 'iii-cloud::watch':
    case 'iii-cloud::auto::deploy':
    case 'iii-cloud::auto::rollback':
    case 'iii-cloud::auto::retry':
      return deployWords(message.functionId, state, input, out)
    case 'iii-cloud::auto::cancel':
      return actWords(['cancel', 'canceling', 'canceled'], 'a deployment', out, state)
    case 'iii-cloud::auto::restart': {
      const group = text(input.group)
      const what = input.engine === true ? 'the engine' : group ? `the group ${group}` : undefined
      // iii cloud took the request; whether it came back up is not in the answer.
      return what ? actWords(['restart', 'restarting', 'asked iii cloud to restart'], what, out, state) : null
    }
    case 'iii-cloud::auto::set': {
      const name = variable(input.name)
      return actWords(['change', 'changing', 'changed'], name ? `the variable ${name}` : 'a variable', out, state)
    }
    case 'iii-cloud::auto::fill':
      return fillWords(input, out, say)
    case 'iii-cloud::status':
      return say(CHECK, 'how things stand on iii cloud')
    case 'iii-cloud::alerts':
      return say(CHECK, 'the alerts of iii cloud')
    case 'iii-cloud::values':
      return say(LOOK_UP, 'which values the project needs')
    case 'iii-cloud::project::resolve': {
      const what = text(out?.repository) ?? namedFiles([input.path])?.thing
      return what ? say(LOOK_UP, `${what} on iii cloud`) : null
    }
    case 'iii-cloud::project::use':
      return useWords(out, say)
    case 'iii-cloud::version::changes':
      return say(['compare', 'comparing', 'compared'], 'two deployments')
    case 'iii-cloud::version::file': {
      const file = namedFiles([input.path])
      return file ? say(['compare', 'comparing', 'compared'], `${file.thing} in two deployments`) : null
    }
    case 'iii-cloud::logs::said':
    case 'iii-cloud::logs::lines': {
      const worker = text(input.worker)
      const env = text(input.environment_id)
      const words = say(READ, `the logs${worker ? ` of ${worker}` : ''}`)
      return out && env ? { ...words, ...place('the logs', { at: 'logs', env, worker }) } : words
    }
    case 'iii-cloud::handoff::brief':
      return say(READ, 'what broke on iii cloud')
    case 'iii-cloud::handoff::worktree': {
      const branch = text(out?.branch)
      if (!branch) return say(['get', 'getting', 'got'], 'a folder to work in')
      const words = out?.created === true ? say(['set up', 'setting up', 'set up'], branch) : say(LOOK_UP, branch)
      return out?.conflict ? { ...words, subtitle: 'Your commits conflict with the branch of the environment' } : words
    }
    case 'iii-cloud::handoff::progress': {
      const note = text(input.note)
      return note ? say(['report', 'reporting', 'reported'], `“${note}”`) : null
    }
    default:
      return null
  }
}

type Say = (forms: ActionForms, thing?: string) => { title: string }

function connectWords(out: Fields | null): Words {
  switch (out?.status) {
    case 'connected':
      return { title: 'Signed in to iii cloud' }
    // The code to type stays on the card.
    case 'waiting':
      return {
        title: 'Asked you to sign in to iii cloud',
        subtitle: 'Only you can finish it',
        ...place('sign in', { at: 'setup', step: 'signin' }),
      }
    case 'signed_out':
    case 'expired':
    case 'error':
      return {
        title: 'Failed to sign in to iii cloud',
        subtitle:
          text(fields(out.error).message) ?? (out.status === 'expired' ? 'The sign-in ran out' : 'Not signed in'),
        failed: true,
      }
    default:
      return null
  }
}

function checkWords(out: Fields, pushed: boolean): Words {
  const commit = sha7(text(out.commit))
  const env = text(out.environment_id)
  if (!commit || !env || typeof out.ready !== 'boolean') return null
  const words = {
    title: `${pushed ? 'Pushed and checked' : 'Checked'} ${commit} for iii cloud`,
    ...place(commit, { at: 'deploy', env }),
  }
  if (out.ready) return { ...words, subtitle: 'Ready to deploy' }
  const run = fields(out.run)
  if (run.status === 'running') return { ...words, subtitle: 'The run on this machine is still going' }
  return { ...words, subtitle: whyNotReady(out, run), failed: true }
}

function whyNotReady(out: Fields, run: Fields): string {
  // The same count as the page's: what the agent or the person has to act on.
  const open = list(out.problems).filter((p) => ['agent', 'person'].includes(String(fields(p).owner))).length
  if (open > 0) return `Not ready: ${open} ${open === 1 ? 'problem' : 'problems'} to solve`
  if (run.status === 'failed') return runLine(run as unknown as NonNullable<Check['run']>)
  const plan = text(fields(out.plan).status)
  return plan && plan !== 'clean' ? `Not ready · ${planLine(out as unknown as Check)}` : 'Not ready to deploy'
}

function secretWords(input: Fields, out: Fields | null, say: Say): Words {
  const name = variable(out?.name) ?? variable(input.name) ?? 'a secret'
  const env = text(out?.environment_id)
  const link = env && name !== 'a secret' ? place(name, { at: 'secrets', env }) : {}
  if (out?.state === 'failed')
    return { title: `Failed to save ${name}`, subtitle: 'It is still open on the iii cloud page', failed: true }
  if (out ? out.state === 'noted' : input.mode === 'not_needed')
    return { ...say(['mark', 'marking', 'marked'], `${name} as not needed`), ...link }
  const words = { ...say(['ask', 'asking', 'asked'], `you for ${name}`), ...link }
  if (out?.state === 'waiting') return { ...words, subtitle: 'Only you can type it, on the iii cloud page' }
  if (out?.state === 'set') return { ...words, subtitle: 'It is set' }
  if (out?.state === 'left_empty') return { ...words, subtitle: 'It was left empty' }
  return words
}

const PROPOSED = { rollback: 'a rollback', cancel: 'canceling', retry: 'another try' } as const

/** It only prepares: the person confirms, so it never reads as done. */
function proposeWords(input: Fields, out: Fields | null, say: Say): Words {
  const forms: ActionForms = ['propose', 'proposing', 'proposed']
  const action = (text(out?.action) ?? text(input.action)) as keyof typeof PROPOSED | undefined
  if (!action || !Object.hasOwn(PROPOSED, action)) return null
  const deployment = fields(out?.deployment)
  const env = text(out?.environment)
  if (typeof deployment.number !== 'number' || !text(deployment.id) || !env || !text(out?.environment_id))
    return say(forms, action === 'cancel' ? 'canceling a deployment' : PROPOSED[action])
  const number = `#${deployment.number}`
  const thing = {
    rollback: `a rollback of ${env} to ${number}`,
    cancel: `canceling deployment ${number} to ${env}`,
    retry: `another try of deployment ${number} to ${env}`,
  }[action]
  return {
    ...say(forms, thing),
    subtitle: 'Nothing changes until you confirm it',
    ...place(number, proposeRoute(out as unknown as Proposal)),
  }
}

/** What an agent did to an environment (`power::Acted`): its outcome says whether it happened. */
function actWords(forms: ActionForms, thing: string, out: Fields | null, state: ReturnType<typeof callState>): Words {
  if (!out) return { title: actionTitle(state, forms, thing) }
  const env = text(out.environment)
  const what = env ? `${thing} on ${env}` : thing
  const { outcome } = fields(out.act)
  if (outcome === 'done') return { title: actionTitle('done', forms, what) }
  if (outcome === 'failed' || outcome === 'not_sent')
    return {
      title: actionTitle('failed', forms, what),
      subtitle: outcome === 'failed' ? 'iii cloud did not do it' : 'Nothing was changed',
      failed: true,
    }
  return {
    title: actionTitle('unanswered', forms, what),
    subtitle: outcome === 'sent' ? 'iii cloud has the request' : 'Nobody knows whether it happened',
  }
}

function fillWords(input: Fields, out: Fields | null, say: Say): Words {
  const items = list(out ? out.filled : input.items).map(fields)
  if (items.length === 0) return null
  const env = text(out?.environment)
  const one = items.length === 1 ? (variable(items[0]?.name) ?? 'a secret') : `${items.length} secrets`
  const words = say(['fill in', 'filling in', 'filled in'], env ? `${one} on ${env}` : one)
  // A placeholder is not a value the app can work with.
  const fake = items.filter((item) => item.how === 'placeholder').length
  if (fake === 0) return words
  return {
    ...words,
    subtitle: items.length === 1 ? 'A placeholder, not a real value' : `${fake} of ${items.length} are placeholders`,
  }
}

function useWords(out: Fields | null, say: Say): Words {
  const environment = fields(out?.environment)
  const name = text(environment.name)
  const id = text(environment.id)
  const forms: ActionForms = ['switch', 'switching', 'switched']
  if (!name || !id) return say(forms, 'to an environment on iii cloud')
  const project = text(fields(out?.cloud_project).name)
  const shown = project ? `${project} · ${name}` : name
  return {
    ...say(forms, `to ${shown}`),
    ...(out?.fell_back_from ? { subtitle: 'The one asked for is gone, so this one was taken' } : {}),
    ...place(shown, { at: 'env', env: id }),
  }
}
