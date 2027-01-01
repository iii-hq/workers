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
      subtitle: 'failed',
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
    for (const id of ['read-file', 'update-file', 'move'])
      expect(coderRowSummary(call(`coder::${id}`, undefined))).toBeNull()
  })
})

describe('a search of the engine', () => {
  it('leaves the words it looked for to the opened row', () => {
    const listed = (input: unknown) =>
      engineRowSummary(call('engine::functions::list', input))?.title
    expect(listed({ search: 'pears' })).toBe('Searched functions')
    expect(listed({})).toBe('Listed functions')
  })
})

describe('an edit that did not work', () => {
  it('says so without the text it looked for', () => {
    const error = {
      code: 'C210',
      message: 'replace pattern "pears" matched 0 times',
    }
    const one = [{ path: 'a.ts', success: false, error }]
    const edit = (results: unknown[]) =>
      coderRowSummary(
        call(
          'coder::update-file',
          { files: [{ path: 'a.ts' }] },
          { output: ok({ results }) },
        ),
      )
    expect(edit(one)).toEqual({
      title: 'Failed to edit a.ts',
      subtitle: 'failed',
      failed: true,
    })
    expect(edit([...one, { path: 'b.ts', success: true }])?.subtitle).toBe(
      '1 of 2 failed',
    )
  })
})

describe('coder::search', () => {
  const input = { query: 'pears', path: 'src' }

  it('says what the agent looks for in its own words, else where', () => {
    expect(coderRowSummary(call('coder::search', input))).toEqual({
      title: 'Searched files in src',
    })
    const description = 'Find where it is used'
    expect(
      coderRowSummary(call('coder::search', input, { description }))?.title,
    ).toBe(description)
  })

  it('leaves the words it looked for to the opened row', () => {
    const states: Partial<FunctionCallMessage>[] = [
      { pendingApproval: true, output: undefined },
      { running: true, output: undefined },
      { output: undefined },
      { output: { error: { message: 'bad pattern pears' } } },
    ]
    for (const state of states) {
      const summary = coderRowSummary(call('coder::search', input, state))
      expect(JSON.stringify(summary)).not.toContain('pears')
    }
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

  it.each([
    ['waits for approval', { pendingApproval: true, output: undefined }],
    [
      'was refused',
      {
        output: { error: { details: { status: 'denied', denied_by: 'user' } } },
      },
    ],
    ['failed', { output: { error: 'no' } }],
    ['still runs', { running: true, output: undefined }],
  ])('links no address of a call that %s', (_, extra) => {
    const url = 'https://example.com/a?confirm=1'
    expect(fetched({ url }, {}, extra)?.link).toBeUndefined()
  })

  it.each(['https://me:hunter2', 'https://me:pa#hunter2@host/'])(
    'has no words for %s, which is no address',
    (url) => {
      expect(webRowSummary(call('web::fetch', { url }))).toBeNull()
    },
  )

  it('links no page that could not be read', () => {
    const url = 'https://example.com/a'
    expect(fetched({ url }, { ok: false, message: 'no' })?.link).toBeUndefined()
    expect(fetched({ url, method: 'options' }, { ok: true })?.title).toBe(
      'Sent an OPTIONS to example.com/a',
    )
  })

  it('names an address in the reason without its query', () => {
    const url = 'https://x.dev/a?key=1'
    const output = { error: `no answer from ${url}` }
    expect(fetched({ url }, {}, { output })?.subtitle).toBe(
      'no answer from x.dev/a',
    )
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
  ])('shows %s without its sign-in and its query', (url, shown) => {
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
      title: 'Started the sub-agent “Checker”',
      link: { text: 'Checker', to: { session: 's2' } },
    })
  })

  it('puts the name of a sub-agent in quotes, also while it waits', () => {
    const waiting = (name?: string) =>
      harnessRowSummary(
        call(
          'harness::spawn',
          { display: { name } },
          { output: undefined, pendingApproval: true },
        ),
      )?.title
    expect(waiting('Checker')).toBe('Start the sub-agent “Checker”')
    expect(waiting()).toBe('Start a sub-agent')
    expect(waiting('the “quick” one')).toBe(
      'Start the sub-agent “the quick one”',
    )
    expect(waiting('”“')).toBe('Start a sub-agent')
  })

  it('links a sub-agent by the name its row shows', () => {
    expect(
      harnessRowSummary(
        call(
          'harness::spawn',
          { display: { name: 'the "quick” one' } },
          { output: ok({ child_session_id: 's2', child_turn_id: 't' }) },
        ),
      ),
    ).toEqual({
      title: 'Started the sub-agent “the quick one”',
      link: { text: 'the quick one', to: { session: 's2' } },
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
