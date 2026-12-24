/**
 * The words on the rows of the kit calls. Most of them only make a plan, so
 * the row says "planned" until the answer says that something was installed.
 */

import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { type ActionForms, callState } from '@iii-dev/console-ui/row-words'
import { unwrapEnvelope } from '../lib/envelope'
import { type Fields, fields, list, listed, LOOK_UP, openIn, plural, READ, say, text, type Words } from './words-shared'

const PLAN: ActionForms = ['plan', 'planning', 'planned']
const INSTALL: ActionForms = ['install', 'installing', 'installed']
const APPLIED: Record<string, ActionForms> = {
  install: INSTALL,
  update: ['update', 'updating', 'updated'],
  remove: ['remove', 'removing', 'removed'],
}
const PLANNED: Record<string, string> = { install: 'install', update: 'update', remove: 'removal' }

const kitLink = (kit: string) => ({ text: kit, to: openIn({ collection: 'kits', kit }) })

/** What the calls that plan or apply a kit answered; null while there is no answer to read. */
function planAnswer(output: Fields): Words {
  const kit = text(output.kit)
  if (!kit) return null
  const plan = fields(output.plan)
  const report = fields(output.report)
  switch (output.status) {
    case 'up_to_date':
      return { title: `Found ${kit} up to date`, link: kitLink(kit) }
    case 'replanned':
      return {
        title: `Failed to apply the plan for ${kit}`,
        subtitle: 'The project changed since the plan. There is a new one to review.',
        failed: true,
      }
    case 'planned': {
      const id = text(plan.plan_id)
      const what = PLANNED[String(plan.kind)]
      const blocked = list(plan.blocking).length > 0
      return {
        ...say(
          'done',
          PLAN,
          what ? `the ${what} of ${kit}` : `the kit ${kit}`,
          id ? { text: kit, to: openIn({ collection: 'kits', plan_id: id }) } : undefined,
        ),
        ...(blocked ? { subtitle: 'It cannot be applied yet' } : {}),
      }
    }
    case 'applied': {
      const forms = APPLIED[String(report.kind)]
      if (!forms) return null
      const version = report.kind === 'update' ? text(report.to) : undefined
      const warnings = list(report.warnings).length
      return {
        ...say(
          'done',
          forms,
          `the kit ${kit}${version ? ` to ${version}` : ''}`,
          report.kind === 'remove' ? undefined : kitLink(kit),
        ),
        ...(warnings > 0 ? { subtitle: `With ${plural(warnings, 'warning')}` } : {}),
      }
    }
    default:
      return null
  }
}

function updatesFound(output: Fields, kit: string | undefined): Words {
  if (!Array.isArray(output.kits)) return null
  if (kit) {
    // The answer has every kit's last check, not only this one's.
    const entry = output.kits.map(fields).find((checked) => checked.kit === kit)
    if (!entry || entry.not_found === true) return null
    const next = text(entry.available)
    const skipped = text(entry.ignored)
    const link = kitLink(kit)
    if (next) return { title: `Found an update for ${kit}`, subtitle: `Version ${next}`, link }
    const none = { title: `Found no update for ${kit}`, link }
    return skipped ? { ...none, subtitle: `Version ${skipped} is skipped` } : none
  }
  const { available } = output
  if (typeof available !== 'number') return null
  return { title: available > 0 ? `Found updates for ${plural(available, 'kit')}` : 'Found no kit updates' }
}

export function kitWords(message: FunctionCallMessage): Words {
  const input = fields(unwrapEnvelope(message.input))
  const output = fields(unwrapEnvelope(message.output))
  const state = callState(message)
  const done = state === 'done'
  const kit = text(input.kit)
  // Whether a plan was applied is only known from the answer.
  const open = done ? 'unread' : state
  switch (message.functionId) {
    case 'directory::download-kit': {
      const answer = done ? planAnswer(output) : null
      if (answer) {
        return output.status === 'planned' && input.apply === true && !answer.subtitle
          ? { ...answer, subtitle: 'Not installed yet: the plan needs a review' }
          : answer
      }
      if (!kit) return null
      return say(open, input.apply === true ? INSTALL : PLAN, `the kit ${kit}`)
    }
    case 'directory::kits::plan-update':
      return (done && planAnswer(output)) || (kit ? say(open, PLAN, `the update of ${kit}`) : null)
    case 'directory::kits::remove':
      // Despite its name it removes nothing yet.
      return (done && planAnswer(output)) || (kit ? say(open, PLAN, `the removal of ${kit}`) : null)
    case 'directory::kits::apply': {
      const workers = list(input.remove_workers).length
      const removing = workers > 0 ? `, removing ${plural(workers, 'worker')}` : ''
      return (done && planAnswer(output)) || say(open, ['apply', 'applying', 'applied'], `a kit plan${removing}`)
    }
    case 'directory::kits::check-updates':
      return (
        (done && updatesFound(output, kit)) ||
        say(state, ['check', 'checking', 'checked'], kit ? `${kit} for updates` : 'the kits for updates')
      )
    case 'directory::kits::list':
      return listed(state, 'kit', output.kits)
    case 'directory::kits::get':
      return kit ? say(state, LOOK_UP, `the kit ${kit}`, kitLink(kit)) : null
    case 'directory::kits::plan': {
      const planned = text(fields(output.plan).kit)
      return say(state, READ, planned ? `the plan for ${planned}` : 'a kit plan')
    }
    case 'directory::kits::discard':
      return done && output.discarded === false
        ? { title: 'Found no kit plan to discard' }
        : say(open, ['discard', 'discarding', 'discarded'], 'a kit plan')
    case 'directory::kits::ignore': {
      const version = text(input.version)
      if (!kit || !version) return null
      return input.ignore === false
        ? say(state, ['offer', 'offering', 'offered'], `version ${version} of ${kit} again`, kitLink(kit))
        : say(state, ['skip', 'skipping', 'skipped'], `version ${version} of ${kit}`, kitLink(kit))
    }
    case 'directory::kits::diff': {
      const path = text(input.path)
      return kit && path
        ? say(state, ['compare', 'comparing', 'compared'], `${path} with the kit ${kit}`, kitLink(kit))
        : null
    }
    default:
      return null
  }
}
