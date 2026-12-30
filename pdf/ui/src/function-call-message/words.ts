/**
 * The words on the row of a `pdf::*` call: which document was read, in the
 * tense of the call, and what of it could not be read. No link: the IDE has no
 * view for a PDF, and the pdf page takes no document to open.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, callState, namedFiles } from '@iii-dev/console-ui/row-words'

type Fields = Record<string, unknown>

const CHECK: ActionForms = ['check', 'checking', 'checked']
const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
const READ: ActionForms = ['read', 'reading', 'read']

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? '' : 's'}`

export function pdfRowSummary(message: FunctionCallMessage): FunctionCallRowSummary | null {
  const input = fields(message.input)
  const output = fields(unwrapEnvelope(message.output))
  const state = callState(message)
  const done = state === 'done'
  // A document can come as its bytes, without a name.
  const document = namedFiles([input.path])?.thing ?? (input.bytes_base64 ? 'a PDF' : undefined)
  if (!document) return null
  const say = (forms: ActionForms, thing: string, subtitle?: string | false) => ({
    title: actionTitle(state, forms, thing),
    ...(done && subtitle ? { subtitle } : {}),
  })
  switch (message.functionId) {
    case 'pdf::classify': {
      const unreadable = Array.isArray(output.pages_needing_ocr) ? output.pages_needing_ocr.length : 0
      const all = typeof output.page_count === 'number' ? ` of ${output.page_count}` : ''
      return say(
        CHECK,
        document,
        unreadable > 0 && `Text that can't be read on ${unreadable}${all} pages`,
      )
    }
    case 'pdf::to-markdown':
    case 'pdf::extract-text': {
      const body = fields(output.body)
      // A scan is a success with nothing in it.
      if (done && body.total_chars === 0) return { title: `Found no text in ${document}` }
      const pages = Array.isArray(input.pages) ? input.pages.length : 0
      return say(
        READ,
        pages > 0 ? `${plural(pages, 'page')} of ${document}` : document,
        output.has_encoding_issues === true
          ? 'The text came out garbled'
          : body.truncated === true && 'Only the first part of the text',
      )
    }
    case 'pdf::extract-items':
      if (done && output.total_count === 0) return { title: `Found no text in ${document}` }
      return say(LOOK_UP, `where the text is in ${document}`, output.truncated === true && 'Only the first part of it')
    case 'pdf::extract-regions': {
      const { region_count: count, regions_needing_ocr: unreadable } = output
      const known = done && typeof count === 'number' && count > 0
      const summary = say(READ, `${known ? plural(count, 'area') : 'parts'} of ${document}`)
      if (!known || typeof unreadable !== 'number' || unreadable === 0) return summary
      // There it also counts an area whose text is fine but forms no table.
      if (input.mode === 'table')
        return unreadable >= count
          ? { title: `Found no table in ${plural(count, 'area')} of ${document}` }
          : { ...summary, subtitle: `${unreadable} of ${count} have no table` }
      return unreadable >= count
        ? {
            title: actionTitle('failed', READ, `${plural(count, 'area')} of ${document}`),
            subtitle: 'No text there that can be read',
            failed: true,
          }
        : { ...summary, subtitle: `${unreadable} of ${count} have no text that can be read` }
    }
    default:
      return null
  }
}
