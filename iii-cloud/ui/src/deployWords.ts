/** The words on the row of a call that answers with a deployment. */

import type { FunctionCallRowSummary } from '@iii-dev/console-ui'
import { type ActionForms, actionTitle, type CallState } from '@iii-dev/console-ui/row-words'
import { failureTitle } from './FailureCard'
import { isFailedDeploy, needsAction, PAGE_ID, planHeld } from './model'
import { openDeploy } from './openDeploy'
import type { Route } from './route'
import type { Deploy } from './types'

export type Fields = Record<string, unknown>
export type Words = FunctionCallRowSummary | null

export const fields = (v: unknown): Fields => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Fields) : {})
export const text = (v: unknown): string | undefined => (typeof v === 'string' && v.trim() ? v.trim() : undefined)

/** A link to a place of the iii cloud page. */
export const place = (shown: string, route: Route): Pick<FunctionCallRowSummary, 'link'> => ({
  // JSON drops the keys a route leaves undefined.
  link: { text: shown, to: { page: PAGE_ID, context: JSON.parse(JSON.stringify(route)) } },
})

/** What each call does, before there is an answer. */
function asked(id: string, input: Fields): [ActionForms, string] {
  switch (id) {
    case 'iii-cloud::watch':
      return [['check', 'checking', 'checked'], 'a deployment']
    case 'iii-cloud::auto::rollback':
      return [['roll back', 'rolling back', 'rolled back'], 'to an older deployment']
    case 'iii-cloud::auto::retry':
      return [['retry', 'retrying', 'retried'], 'a failed deployment']
    case 'iii-cloud::auto::deploy':
      return [['deploy', 'deploying', 'deployed'], 'to iii cloud, which in production merges its pull request']
    default:
      return typeof input.pr === 'number'
        ? [['merge', 'merging', 'merged'], `pull request #${input.pr} and deploy it to iii cloud`]
        : [['deploy', 'deploying', 'deployed'], 'to iii cloud']
  }
}

function deployOf(out: Fields | null): Deploy | null {
  return out &&
    text(out.id) &&
    text(out.environment_id) &&
    text(out.status) &&
    text(out.outcome) &&
    typeof out.number === 'number'
    ? (out as unknown as Deploy)
    : null
}

export function deployWords(id: string, state: CallState, input: Fields, out: Fields | null): Words {
  const d = deployOf(out)
  if (!d) {
    // An answer nobody can read must not claim a deployment.
    if (state === 'done') return null
    const [forms, thing] = asked(id, input)
    return { title: actionTitle(state, forms, thing) }
  }
  const number = `#${d.number}`
  const link = place(number, openDeploy(d))
  if (isFailedDeploy(d)) return { title: `Deployment ${number} failed`, subtitle: whyFailed(d), failed: true, ...link }
  if (planHeld(d))
    return {
      title: `Deployment ${number} is blocked`,
      subtitle: "iii cloud's plan has problems: a fixed commit replaces it",
      failed: true,
      ...link,
    }
  if (needsAction(d)) return { title: `Deployment ${number} was held for your approval`, ...link }
  switch (d.outcome) {
    case 'running':
      return id === 'iii-cloud::watch'
        ? { title: `Checked deployment ${number}`, subtitle: 'It was still on its way', ...link }
        : { title: `${STARTED[id] ?? 'Started'} deployment ${number}`, subtitle: 'It was still on its way', ...link }
    case 'ready':
      return { title: `Deployment ${number} is ready`, ...link }
    case 'canceled':
      return { title: `Deployment ${number} was canceled`, ...link }
    case 'replaced':
      return { title: `Deployment ${number} was replaced by a newer one`, ...link }
    default:
      return null
  }
}

/** A rollback and a retry are new deployments too. */
const STARTED: Record<string, string> = {
  'iii-cloud::auto::rollback': 'Started the rollback as',
  'iii-cloud::auto::retry': 'Started another try as',
}

function whyFailed(d: Deploy): string {
  const { error, failure } = d
  return text(fields(failure).title) || text(fields(error).stage) ? failureTitle(d) : 'It never went live'
}
