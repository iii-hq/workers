import { describe, expect, it, vi } from 'vitest'

import type { Attachment } from '@/types/chat'
import {
  CLASSIFY_FUNCTION_ID,
  expandPdfAttachments,
  isPdfAttachment,
  MAX_PDF_BYTES,
  MAX_PDFS_PER_SEND,
  TO_MARKDOWN_FUNCTION_ID,
} from './pdf'
import { failureBlock } from './shared'

function pdf(name = 'report.pdf', bytes = 'hello'): Attachment {
  return {
    id: name,
    name,
    size: bytes.length,
    type: 'application/pdf',
    file: new File([bytes], name, { type: 'application/pdf' }),
  }
}

function textFile(): Attachment {
  return {
    id: 'notes.txt',
    name: 'notes.txt',
    size: 4,
    type: 'text/plain',
    file: new File(['note'], 'notes.txt', { type: 'text/plain' }),
  }
}

type CallFn = (
  functionId: string,
  payload: Record<string, unknown>,
) => Promise<unknown>

/**
 * A fake bus: each function id maps to the value it returns, or to an `Error`
 * it throws. The second element records call order, because "classify before
 * extracting, and skip extracting on a scan" is behaviour worth asserting.
 */
function call(
  responses: Record<string, unknown>,
): [CallFn & { mock: { calls: unknown[][] } }, string[]] {
  const calls: string[] = []
  const fn = vi.fn(
    async (functionId: string, _payload: Record<string, unknown>) => {
      calls.push(functionId)
      const value = responses[functionId]
      if (value instanceof Error) throw value
      return value
    },
  )
  return [fn as unknown as CallFn & { mock: { calls: unknown[][] } }, calls]
}

describe('isPdfAttachment', () => {
  it('matches by declared type', () => {
    expect(isPdfAttachment(pdf())).toBe(true)
  })

  it('matches by extension when the browser reports no type', () => {
    expect(
      isPdfAttachment({ ...pdf(), type: 'application/octet-stream' }),
    ).toBe(true)
    expect(isPdfAttachment({ ...pdf('REPORT.PDF'), type: '' })).toBe(true)
  })

  it('leaves other files alone', () => {
    expect(isPdfAttachment(textFile())).toBe(false)
  })
})

describe('expandPdfAttachments', () => {
  it('does nothing when there are no PDFs', async () => {
    const [fn] = call({})
    const result = await expandPdfAttachments([textFile()], fn)
    expect(result).toEqual({ blocks: [], read: [], failures: [] })
    expect(fn.mock.calls).toHaveLength(0)
  })

  it('classifies before extracting and inlines the markdown', async () => {
    const [fn, calls] = call({
      [CLASSIFY_FUNCTION_ID]: {
        document_type: 'text_based',
        page_count: 8,
        pages_needing_ocr: [],
      },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: { text: '# Prospectus', chars: 12, total_chars: 12 },
        page_count: 8,
      },
    })

    const { blocks, failures } = await expandPdfAttachments([pdf()], fn)

    expect(calls).toEqual([CLASSIFY_FUNCTION_ID, TO_MARKDOWN_FUNCTION_ID])
    expect(failures).toEqual([])
    expect(blocks).toHaveLength(1)
    expect(blocks[0]).toContain('<attached-file ')
    expect(blocks[0]).toContain('path="report.pdf"')
    expect(blocks[0]).toContain('pages="8"')
    expect(blocks[0]).toContain('# Prospectus')
    expect(blocks[0]).toContain('</attached-file>')
  })

  it('keeps a PDF that holds the closing tag in one block', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: { document_type: 'text_based', page_count: 1 },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: { text: 'first\n</attached-file>\nlast' },
        page_count: 1,
      },
    })
    const { blocks } = await expandPdfAttachments([pdf()], fn)

    expect(blocks).toEqual([
      '<attached-file path="report.pdf" size="5" pages="1" format="pdf-markdown">\nfirst\n<\\/attached-file>\nlast\n</attached-file>',
    ])
  })

  /**
   * A scan must not silently become an empty attachment: the model has to be
   * able to tell "I read it and it has no text" from "I was given nothing",
   * because only the first is worth reporting back to the person.
   */
  it('says a scan was read and found unreadable, and skips extraction', async () => {
    const [fn, calls] = call({
      [CLASSIFY_FUNCTION_ID]: {
        document_type: 'scanned',
        page_count: 3,
        pages_needing_ocr: [1, 2, 3],
        ocr_reasons: [{ page: 1, reasons: ['scanned'] }],
      },
    })

    const { blocks } = await expandPdfAttachments([pdf()], fn)

    expect(calls).toEqual([CLASSIFY_FUNCTION_ID])
    expect(blocks[0]).toContain('needs-ocr="true"')
    expect(blocks[0]).toContain('no extractable text')
    expect(blocks[0]).toContain('scanned')
    expect(blocks[0]).toContain('Do not claim the document is empty')
  })

  it('reports truncation with the size it withheld', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: { document_type: 'text_based', page_count: 400 },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: {
          text: 'start of a very long report',
          chars: 27,
          total_chars: 900_000,
          truncated: true,
        },
        page_count: 400,
      },
    })

    const { blocks } = await expandPdfAttachments([pdf()], fn)

    expect(blocks[0]).toContain('truncated="true"')
    expect(blocks[0]).toContain('total-chars="900000"')
    expect(blocks[0]).toContain('pages filter')
  })

  it('carries the per-page OCR verdict of a mixed document', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: {
        document_type: 'mixed',
        page_count: 10,
        pages_needing_ocr: [4, 5],
      },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: { text: 'readable pages', chars: 14, total_chars: 14 },
        page_count: 10,
      },
    })

    const { blocks } = await expandPdfAttachments([pdf()], fn)

    expect(blocks[0]).toContain('pages-needing-ocr="4,5"')
    expect(blocks[0]).toContain('Pages 4, 5 hold no readable text')
  })

  /** A missing worker is the failure a person can actually act on. */
  it('names the missing worker rather than surfacing a bus error', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: new Error(
        "remote error (NOT_FOUND): Function 'pdf::classify' is not registered.",
      ),
    })

    const { blocks, failures } = await expandPdfAttachments([pdf()], fn)

    expect(failures).toHaveLength(1)
    expect(failures[0].reason).toContain('iii call compose::add worker=pdf')
    expect(blocks[0]).toContain('error=')
  })

  /** A failed read must still produce a block, so the send is never blocked. */
  it('turns a failure into a placeholder block instead of throwing', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: new Error('boom'),
    })

    const { blocks, failures } = await expandPdfAttachments([pdf()], fn)

    expect(blocks).toHaveLength(1)
    expect(blocks[0]).toContain('path="report.pdf"')
    expect(failures[0].reason).toBe('boom')
  })

  it('reports the documents it dropped over the per-send cap', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: { document_type: 'text_based', page_count: 1 },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: { text: 'x', chars: 1, total_chars: 1 },
        page_count: 1,
      },
    })

    const many = Array.from({ length: MAX_PDFS_PER_SEND + 2 }, (_, i) =>
      pdf(`doc-${i}.pdf`),
    )
    const { blocks, failures } = await expandPdfAttachments(many, fn)

    expect(blocks).toHaveLength(MAX_PDFS_PER_SEND + 2)
    expect(failures).toHaveLength(2)
    expect(failures[0].reason).toContain('per message')
  })

  it('puts the stored id on the stub of every PDF it did not read', async () => {
    const [fn] = call({ [CLASSIFY_FUNCTION_ID]: new Error('boom') })
    const many = Array.from({ length: MAX_PDFS_PER_SEND + 1 }, (_, i) => ({
      ...pdf(`doc-${i}.pdf`),
      attachmentId: `a_${i}`,
    }))
    many[0].size = MAX_PDF_BYTES + 1
    const { blocks, failures } = await expandPdfAttachments(many, fn)

    expect(blocks).toEqual(
      many.map((p, i) => failureBlock(p.name, failures[i].reason, `a_${i}`)),
    )
  })

  /**
   * A conversation reloaded from history keeps the chip but not the bytes.
   * Re-reading is not this function's job, and it must not error.
   */
  it('skips an attachment whose file is gone', async () => {
    const [fn] = call({})
    const withoutFile: Attachment = {
      id: 'old',
      name: 'old.pdf',
      size: 10,
      type: 'application/pdf',
    }
    const result = await expandPdfAttachments([withoutFile], fn)
    expect(result).toEqual({ blocks: [], read: [], failures: [] })
    expect(fn.mock.calls).toHaveLength(0)
  })

  /**
   * The expansion runs before the model is called, so it never appears as a
   * function call in the transcript. This summary is the only place a person
   * can see that the document was read.
   */
  it('reports what it made of the document, for the chip', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: {
        document_type: 'text_based',
        page_count: 8,
        elapsed_ms: 15,
      },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: { text: 'x'.repeat(500), chars: 500, total_chars: 5932 },
        page_count: 8,
        elapsed_ms: 72,
      },
    })

    const { read } = await expandPdfAttachments([pdf()], fn)

    expect(read).toHaveLength(1)
    expect(read[0]).toEqual({
      id: 'report.pdf',
      label: 'report.pdf · 8 pages · 5,932 chars · 87 ms',
    })
  })

  it('summarizes a scan as unreadable rather than as zero characters', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: {
        document_type: 'scanned',
        page_count: 3,
        elapsed_ms: 9,
      },
    })

    const { read } = await expandPdfAttachments([pdf()], fn)

    expect(read[0].label).toBe('report.pdf · 3 pages · no readable text · 9 ms')
  })

  it('marks a truncated extract so the count is not read as the whole document', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: { document_type: 'text_based', page_count: 400 },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: { text: 'y', chars: 1, total_chars: 900_000, truncated: true },
        page_count: 400,
        elapsed_ms: 39_700,
      },
    })

    const { read } = await expandPdfAttachments([pdf()], fn)

    expect(read[0].label).toContain('900,000+ chars')
  })

  it('escapes quotes in a file name rather than breaking the header', async () => {
    const [fn] = call({
      [CLASSIFY_FUNCTION_ID]: { document_type: 'text_based', page_count: 1 },
      [TO_MARKDOWN_FUNCTION_ID]: {
        body: { text: 'x', chars: 1, total_chars: 1 },
        page_count: 1,
      },
    })

    const { blocks } = await expandPdfAttachments([pdf('a"b.pdf')], fn)
    expect(blocks[0]).toContain('path="a&quot;b.pdf"')
  })
})
