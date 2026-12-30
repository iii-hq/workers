import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { pdfRowSummary } from './words'

const ok = (details: unknown) => ({ content: [], details })

function words(op: string, input: unknown, output: unknown = {}, extra: Partial<FunctionCallMessage> = {}) {
  return pdfRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `pdf::${op}`,
    input,
    output: ok(output),
    createdAt: 0,
    ...extra,
  })
}
const report = { path: '/docs/report.pdf' }

describe('pdf::*', () => {
  it('names the document in the tense of the call', () => {
    const declined = { error: { details: { status: 'denied', denied_by: 'user' } } }
    expect(words('to-markdown', report, { body: { total_chars: 9 } })).toEqual({ title: 'Read report.pdf' })
    expect(words('to-markdown', report, {}, { running: true, output: undefined })).toEqual({ title: 'Reading report.pdf' })
    expect(words('extract-text', report, {}, { output: { error: { message: 'x' } } })).toEqual({
      title: 'Failed to read report.pdf',
    })
    expect(words('classify', report, {}, { output: declined })).toEqual({ title: 'Declined to check report.pdf' })
    expect(words('classify', { bytes_base64: 'JVBE', password: 'hunter2' })).toEqual({ title: 'Checked a PDF' })
  })

  it.each([
    ['classify', {}, { page_count: 12, pages_needing_ocr: [2, 3] }, 'Checked report.pdf', "Text that can't be read on 2 of 12 pages"],
    ['to-markdown', {}, { body: { total_chars: 0 } }, 'Found no text in report.pdf', undefined],
    ['to-markdown', { pages: [1] }, { body: { total_chars: 9, truncated: true } }, 'Read 1 page of report.pdf', 'Only the first part of the text'],
    ['to-markdown', {}, { body: { total_chars: 9 }, has_encoding_issues: true }, 'Read report.pdf', 'The text came out garbled'],
    ['extract-items', {}, { total_count: 40 }, 'Looked up where the text is in report.pdf', undefined],
    ['extract-regions', {}, { region_count: 3, regions_needing_ocr: 1 }, 'Read 3 areas of report.pdf', '1 of 3 have no text that can be read'],
  ])('%s %j %j', (op, input, output, title, subtitle) => {
    expect(words(op, { ...report, ...input }, output)).toEqual(subtitle ? { title, subtitle } : { title })
  })

  it('areas that all came back unreadable are a failure', () => {
    expect(words('extract-regions', report, { region_count: 2, regions_needing_ocr: 2 })).toEqual({
      title: 'Failed to read 2 areas of report.pdf',
      subtitle: 'No text there that can be read',
      failed: true,
    })
  })

  it('areas without a table are no failure to read', () => {
    const tables = { ...report, mode: 'table' }
    expect(words('extract-regions', tables, { region_count: 2, regions_needing_ocr: 2 })).toEqual({
      title: 'Found no table in 2 areas of report.pdf',
    })
    expect(words('extract-regions', tables, { region_count: 3, regions_needing_ocr: 1 })).toEqual({
      title: 'Read 3 areas of report.pdf',
      subtitle: '1 of 3 have no table',
    })
  })

  it('says nothing without a document', () => {
    for (const input of [undefined, null, 'half {', {}]) expect(words('classify', input)).toBeNull()
  })
})
