/**
 * The words on the row of an `a2ui::*` call: which interface it was, and what
 * happened to it. The messages, the data and the context come redacted, so
 * nothing here reads them.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, callState } from '@iii-dev/console-ui/row-words'

type Fields = Record<string, unknown>

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

const MAKE: ActionForms = ['make', 'making', 'made']
const CHANGE: ActionForms = ['change', 'changing', 'changed']
const DELETE: ActionForms = ['delete', 'deleting', 'deleted']
const LIST: ActionForms = ['list', 'listing', 'listed']
const READ: ActionForms = ['read', 'reading', 'read']

export function a2uiRowSummary(message: FunctionCallMessage): FunctionCallRowSummary | null {
  const state = callState(message)
  const input = fields(message.input)
  const out = fields(state === 'done' ? unwrapEnvelope(message.output) : undefined)
  const shown = text(out.surface_id)
  const say = (forms: ActionForms, thing: string) => ({ title: actionTitle(state, forms, thing) })

  /** Names the interface, and opens it once an answer shows it is there. */
  const about = (forms: ActionForms, before = '', after = ''): FunctionCallRowSummary => {
    // A deleted one answers with a stand-in for its title.
    const gone = forms === DELETE
    const title = gone ? undefined : (text(out.title) ?? text(input.title) ?? text(fields(input.package).title))
    const name = title ?? shown ?? text(input.surface_id)
    const summary = say(forms, `${before}${name ?? 'an interface'}${after}`)
    return name && shown && !gone
      ? { ...summary, link: { text: name, to: { page: 'a2ui', context: { surfaceId: shown } } } }
      : summary
  }
  const counted = (items: unknown, one: string) => {
    const count = Array.isArray(items) ? items.length : undefined
    return say(LIST, `${count === undefined ? '' : `${count} `}${one}${count === 1 ? '' : 's'}`)
  }
  const template = text(input.template_id)

  switch (message.functionId) {
    case 'a2ui::generate':
      return about(input.replace === true ? ['replace', 'replacing', 'replaced'] : MAKE)
    case 'a2ui::surface::apply':
      // One batch can make, change or delete it, and the batch is redacted:
      // only the answer tells a deletion.
      if (state === 'waiting') return { title: 'Make, change or delete an interface' }
      if (state === 'done' && !text(out.status)) return null
      if (out.status === 'deleted') return about(DELETE)
      return about(shown ? ['draw', 'drawing', 'drew'] : CHANGE)
    case 'a2ui::surface::patch':
      return about(CHANGE)
    case 'a2ui::surface::delete':
      return about(DELETE)
    case 'a2ui::surface::get':
      return about(READ)
    case 'a2ui::surface::list':
      return counted(out.surfaces, 'interface')
    case 'a2ui::surface::history':
      return about(LIST, 'the older versions of ')
    case 'a2ui::surface::undo':
      return about(['take', 'taking', 'took'], '', ' back to an older version')
    case 'a2ui::surface::duplicate':
      // Until there is an answer, only the original has a name.
      return shown
        ? about(MAKE, 'the copy ')
        : say(['copy', 'copying', 'copied'], text(input.surface_id) ?? 'an interface')
    case 'a2ui::surface::pin':
      if (typeof input.pinned !== 'boolean') return null
      return about(input.pinned ? ['pin', 'pinning', 'pinned'] : ['unpin', 'unpinning', 'unpinned'])
    case 'a2ui::surface::import':
      return about(['import', 'importing', 'imported'])
    case 'a2ui::surface::export':
      return about(['export', 'exporting', 'exported'])
    case 'a2ui::surface::export-code':
      return about(['turn', 'turning', 'turned'], '', ' into code')
    case 'a2ui::binding::set':
      return about(['connect', 'connecting', 'connected'], '', ' to live data')
    case 'a2ui::binding::delete':
      return about(['remove', 'removing', 'removed'], 'a live value from ')
    case 'a2ui::template::list':
      return counted(out.templates, 'template')
    case 'a2ui::template::save':
      return template ? say(['save', 'saving', 'saved'], `the template ${text(out.title) ?? template}`) : null
    case 'a2ui::template::get':
      return template ? say(READ, `the template ${text(out.title) ?? template}`) : null
    case 'a2ui::template::apply':
      return about(MAKE, '', ' from a template')
    case 'a2ui::template::delete':
      return template ? say(DELETE, `the template ${template}`) : null
    // The page's own calls, and any this console does not know yet.
    default:
      return null
  }
}
