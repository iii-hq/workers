import { describe, expect, it } from 'vitest'
import type { FunctionCallMessage } from '@/types/chat'
import {
  coderRowSummary,
  engineRowSummary,
  harnessRowSummary,
  stateRowSummary,
  webRowSummary,
} from './built-in-words'

const ok = (details: unknown) => ({ content: [], details })
const call = (
  functionId: string,
  input: unknown,
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id: 'm',
  role: 'function-call',
  functionId,
  input,
  output: ok({}),
  createdAt: 0,
  ...extra,
})

describe('coder::*', () => {
  it('names one file and opens it at the line that was read', () => {
    expect(
      coderRowSummary(
        call('coder::read-file', { path: 'src/a.ts', line_from: 40 }),
      ),
    ).toEqual({
      title: 'Read a.ts',
      link: { text: 'a.ts', to: { file: 'src/a.ts', line: 40 } },
    })
  })

  it('counts several files', () => {
    expect(
      coderRowSummary(
        call('coder::read-file', { paths: ['a', { path: 'b', line_from: 3 }] }),
      ),
    ).toEqual({ title: 'Read 2 files' })
  })

  it('a batch that failed inside a call that succeeded says so', () => {
    const files = [{ path: 'a.ts' }, { path: 'b.ts' }]
    const results = [
      { path: 'a.ts', success: true },
      { path: 'b.ts', success: false, error: { message: 'no match' } },
    ]
    expect(
      coderRowSummary(
        call('coder::update-file', { files }, { output: ok({ results }) }),
      ),
    ).toEqual({
      title: 'Edited 2 files',
      subtitle: '1 of 2 failed',
      failed: true,
    })
    expect(
      coderRowSummary(
        call(
          'coder::update-file',
          { files: files.slice(1) },
          { output: ok({ results: results.slice(1) }) },
        ),
      ),
    ).toMatchObject({
      title: 'Failed to edit b.ts',
      subtitle: 'no match',
      failed: true,
    })
  })

  it('does not link a file while its name is being written, nor a gone one', () => {
    expect(
      coderRowSummary(
        call(
          'coder::create-file',
          { files: [{ path: 'src/a' }] },
          { running: true, output: undefined },
        ),
      ),
    ).toEqual({ title: 'Creating a' })
    expect(
      coderRowSummary(call('coder::delete-file', { paths: ['a.ts'] })),
    ).toEqual({ title: 'Deleted a.ts' })
  })

  it('a move that failed inside the call names the file where it still is', () => {
    const results = [
      { from: 'a', to: 'b', success: false, error: { message: 'exists' } },
    ]
    expect(
      coderRowSummary(
        call(
          'coder::move',
          { files: [{ from: 'src/old.ts', to: 'src/new.ts' }] },
          { output: ok({ results }) },
        ),
      ),
    ).toEqual({
      title: 'Failed to move old.ts',
      subtitle: 'exists',
      failed: true,
    })
  })

  it('words the one file a call gives without the list', () => {
    expect(
      coderRowSummary(
        call('coder::create-file', { path: 'src/a.ts', content: '' }),
      )?.title,
    ).toBe('Created a.ts')
  })

  it('has no words without arguments', () => {
    for (const id of ['read-file', 'update-file', 'search', 'move'])
      expect(coderRowSummary(call(`coder::${id}`, undefined))).toBeNull()
  })
})

describe('web::fetch', () => {
  it('shows the address without its query and opens all of it', () => {
    const url = 'https://example.com/docs?key=abc'
    expect(webRowSummary(call('web::fetch', { url }))).toEqual({
      title: 'Fetched example.com/docs',
      link: { text: 'example.com/docs', to: { url } },
    })
  })

  it('an answer that is an error reads as a failure', () => {
    expect(
      webRowSummary(
        call(
          'web::fetch',
          { url: 'https://example.com/' },
          {
            output: ok({ ok: false, error: 'timeout', message: 'took 30 s' }),
          },
        ),
      ),
    ).toMatchObject({
      title: 'Failed to fetch example.com',
      subtitle: 'took 30 s',
      failed: true,
    })
  })
})

describe('web::fetch, beyond a page', () => {
  const fetched = (input: object, details: object, extra = {}) =>
    webRowSummary(call('web::fetch', input, { output: ok(details), ...extra }))

  it('names a method that changes something, and links nothing', () => {
    expect(
      fetched(
        { url: 'https://api.example.com/users/5', method: 'delete' },
        {},
        { pendingApproval: true, output: undefined },
      ),
    ).toEqual({ title: 'Send a DELETE to api.example.com/users/5' })
  })

  it("a server's error is one", () => {
    expect(
      fetched(
        { url: 'https://example.com/a' },
        { ok: true, status: 500, status_text: 'Internal Server Error' },
      ),
    ).toMatchObject({
      title: 'Fetched example.com/a',
      subtitle: 'HTTP 500 Internal Server Error',
      failed: true,
    })
  })

  it('a reason that names the address leaves out its query too', () => {
    const message = 'error sending request for url (https://x.dev/a?key=SECRET)'
    expect(
      fetched({ url: 'https://x.dev/a' }, { ok: false, message })?.subtitle,
    ).toBe('error sending request for url (x.dev/a)')
  })

  it.each([
    ['example.com/v1?key=SECRET', 'example.com/v1'],
    ['https://me:pass@', undefined],
    ['https://me:SECRET@example.com/a', 'example.com/a'],
  ])('shows no secret of %s', (url, shown) => {
    const title = fetched(
      { url },
      {},
      { running: true, output: undefined },
    )?.title
    expect(title ?? '').not.toMatch(/SECRET|pass/)
    if (shown) expect(title).toBe(`Fetching ${shown}`)
  })
})

describe('the rest', () => {
  it('names a sub-agent and opens its chat', () => {
    expect(
      harnessRowSummary(
        call(
          'harness::spawn',
          { display: { name: 'Checker' } },
          { output: ok({ child_session_id: 's2', child_turn_id: 't' }) },
        ),
      ),
    ).toEqual({
      title: 'Started Checker',
      link: { text: 'Checker', to: { session: 's2' } },
    })
  })

  it('does not claim to have removed what was not there', () => {
    for (const [id, output] of [
      ['harness::unobserve', { removed: false }],
      ['engine::observers::dispose', { disposed: false }],
    ] as const)
      expect(
        engineRowSummary(call(id, { id: 'o' }, { output: ok(output) }))?.title,
      ).toBe('Found no observer to remove')
  })

  it('words lookups and state', () => {
    expect(
      engineRowSummary(
        call('engine::functions::info', { function_ids: ['a::b', 'c::d'] }),
      )?.title,
    ).toBe('Looked up 2 functions')
    expect(
      stateRowSummary(call('state::set', { scope: 'notes', key: 'k' }))?.title,
    ).toBe('Saved notes / k in state')
  })
})
