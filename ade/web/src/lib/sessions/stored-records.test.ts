import { describe, expect, it } from 'vitest'
import {
  directCallEnvelope,
  functionOfStoredType,
  heldCall,
  observerFiredOf,
  sourceOfStored,
  takesArgs,
  wrappedArguments,
} from './stored-records'

describe('sourceOfStored', () => {
  it('reads the console asset types as ade::ui::asset with kind and path', () => {
    for (const kind of ['script', 'style', 'module']) {
      expect(
        sourceOfStored(`console:${kind}`, { path: `state/page.${kind}` }),
      ).toEqual({
        function_id: 'ade::ui::asset',
        args: { kind, path: `state/page.${kind}` },
      })
    }
    expect(sourceOfStored('console:assets', {})).toEqual({
      function_id: 'ade::ui::on-assets-changed',
    })
  })

  it('reads the call hooks as on-pre-call and on-post-call', () => {
    expect(functionOfStoredType('harness::hook::pre-trigger')).toBe(
      'harness::hook::on-pre-call',
    )
    expect(functionOfStoredType('harness::hook::post-trigger')).toBe(
      'harness::hook::on-post-call',
    )
    expect(
      sourceOfStored('harness::hook::pre-trigger', {
        functions: ['shell::exec'],
        timeout_ms: 2000,
        on_error: 'allow',
      }),
    ).toEqual({
      function_id: 'harness::hook::on-pre-call',
      args: { functions: ['shell::exec'], timeout_ms: 2000, on_error: 'allow' },
    })
  })

  it('keeps a hook config as the observer args', () => {
    expect(
      sourceOfStored('harness::hook::post-turn', {
        sessions: ['session-1'],
        priority: 10,
        timeout_ms: 5000,
        metadata: { action: 'check the answer' },
      }),
    ).toEqual({
      function_id: 'harness::hook::on-post-turn',
      args: { sessions: ['session-1'], priority: 10, timeout_ms: 5000 },
    })
  })

  it('maps a configuration watch to input.id', () => {
    expect(
      sourceOfStored('configuration', {
        configuration_id: 'llm-router',
        event_types: ['configuration:updated'],
      }),
    ).toEqual({
      function_id: 'configuration::on-updated',
      filters: { 'input.id': { $eq: 'llm-router' } },
    })
  })

  it('maps an error log watch to severity_number 17 and up', () => {
    expect(sourceOfStored('log', { level: 'error' })).toEqual({
      function_id: 'observability::on-log',
      filters: { 'input.severity_number': { $gte: 17 } },
    })
    expect(sourceOfStored('log', { level: 'info' })).toEqual({
      function_id: 'observability::on-log',
    })
  })

  it('maps the engine and trace types without filters', () => {
    expect(sourceOfStored('trace', { status: 'error' })).toEqual({
      function_id: 'observability::on-span',
    })
    expect(sourceOfStored('engine::functions-available', {})).toEqual({
      function_id: 'engine::on-functions-changed',
    })
    expect(sourceOfStored('engine::workers-available', {})).toEqual({
      function_id: 'engine::on-workers-changed',
    })
  })

  it('maps a compose operation watch to its operation and terminal flag', () => {
    expect(
      sourceOfStored('compose-operation', {
        operation_id: 'op-1',
        terminal_only: true,
      }),
    ).toEqual({
      function_id: 'compose::on-operation-progress',
      filters: {
        'input.operation_id': { $eq: 'op-1' },
        'input.terminal': { $eq: true },
      },
    })
  })

  it('keeps only the fields the cron, timer and stream sources read', () => {
    expect(
      sourceOfStored('cron', { expression: '0 * * * * * *', metadata: {} }),
    ).toEqual({
      function_id: 'cron::on-tick',
      args: { expression: '0 * * * * * *' },
    })
    expect(sourceOfStored('timer', { at: 1700000000000 })).toEqual({
      function_id: 'harness::on-timer',
      args: { at: 1700000000000 },
    })
    expect(
      sourceOfStored('stream', {
        stream_name: 'chat',
        group_id: 'room-1',
        id: 'x',
      }),
    ).toEqual({
      function_id: 'stream::on-changed',
      filters: {
        'input.stream_name': { $eq: 'chat' },
        'input.group_id': { $eq: 'room-1' },
      },
    })
  })

  it('reads other worker types by the naming rule, with args or filters', () => {
    expect(sourceOfStored('claude::agent-event', { session_id: 's' })).toEqual({
      function_id: 'claude::on-agent-event',
      args: { session_id: 's' },
    })
    expect(sourceOfStored('kanban:change', { board: 'b' })).toEqual({
      function_id: 'kanban::on-change',
      args: { board: 'b' },
    })
    expect(
      sourceOfStored('browser::navigated', { tab_id: 't', nested: { a: 1 } }),
    ).toEqual({
      function_id: 'browser::on-navigated',
      filters: { 'input.tab_id': { $eq: 't' } },
    })
  })
})

describe('takesArgs', () => {
  it('lists every function of the contract that takes args', () => {
    const withArgs = [
      'cron::on-tick',
      'http::on-request',
      'queue::on-message',
      'database::on-row-changed',
      'harness::hook::on-post-install',
      'harness::hook::on-pre-command',
      'harness::hook::on-pre-model-switch',
      'harness::hook::on-post-model-switch',
      'harness::hook::on-pre-turn',
      'harness::hook::on-post-file-change',
      'harness::hook::on-post-folder-opened',
      'harness::hook::on-post-session-start',
      'harness::hook::on-pre-generate',
      'harness::hook::on-pre-message-shown',
      'harness::hook::on-post-generate',
      'harness::hook::on-pre-call',
      'harness::hook::on-post-call',
      'harness::hook::on-post-call-refused',
      'harness::hook::on-post-call-batch',
      'harness::hook::on-post-folder-change',
      'harness::hook::on-pre-subagent',
      'harness::hook::on-pre-task-create',
      'harness::hook::on-pre-task-complete',
      'harness::hook::on-post-turn',
      'harness::hook::on-post-turn-failed',
      'harness::hook::on-pre-compact',
      'harness::on-timer',
      'ade::ui::asset',
      'shell::on-changed',
      'shell::on-git-changed',
      'shell::on-job-finished',
      'github::pr::on-event',
      'storage::on-object-created',
      'storage::on-object-deleted',
      'kanban::on-change',
      'kanban::on-comment',
      'stories::on-changed',
      'computer::on-frame-changed',
      'browser::on-frame-event',
      'browser::on-crawl-item',
      'ios-simulator::on-frame-event',
      'demo::on-counter-changed',
      ...[
        'claude',
        'codex',
        'cursor',
        'devin',
        'grok',
        'hermes',
        'opencode',
        'pi',
      ].flatMap((agent) => [
        `${agent}::on-agent-event`,
        `${agent}::on-raw-event`,
      ]),
    ]
    for (const functionId of withArgs) expect(takesArgs(functionId)).toBe(true)
    for (const functionId of [
      'state::on-changed',
      'configuration::on-updated',
      'harness::on-turn-completed',
      'session::on-created',
    ]) {
      expect(takesArgs(functionId)).toBe(false)
    }
  })
})

describe('observerFiredOf', () => {
  it('reads a stored post-turn validator record with its args', () => {
    expect(
      observerFiredOf({
        subscription_id: 'sub-1',
        trigger_id: 'trig-1',
        trigger_type: 'harness::hook::post-turn',
        config: { sessions: ['session-1'], priority: 10 },
        target: 'fp::pipe',
        once: false,
        retired: false,
        fired_at: 3,
      }),
    ).toEqual({
      observer_id: 'sub-1',
      function_id: 'harness::hook::on-post-turn',
      args: { sessions: ['session-1'], priority: 10 },
      target: 'fp::pipe',
      once: false,
      retired: false,
      fired_at: 3,
    })
  })

  it('reads a stored console asset record as ade::ui::asset', () => {
    expect(
      observerFiredOf({
        subscription_id: 'sub-2',
        trigger_type: 'console:module',
        config: { path: 'ide/xterm.js' },
        target: 'ide::ui::content',
        once: false,
        retired: true,
        fired_at: 4,
      }),
    ).toMatchObject({
      observer_id: 'sub-2',
      function_id: 'ade::ui::asset',
      args: { kind: 'module', path: 'ide/xterm.js' },
    })
  })
})

describe('directCallEnvelope', () => {
  const read = 'coder::read-file'

  it('reads the wrapper arguments of a direct call', () => {
    expect(
      directCallEnvelope(read, {
        description: '  Read the config ',
        payload: '{"paths":["a.txt"]}',
      }),
    ).toEqual({ description: 'Read the config', payload: { paths: ['a.txt'] } })
    expect(directCallEnvelope(read, { payload: { key: 'k' } })).toEqual({
      payload: { key: 'k' },
    })
    // The harness never routed a direct call's namespace.
    expect(
      directCallEnvelope(read, {
        namespace: 'laptop',
        description: ' ',
        payload: {},
      }),
    ).toEqual({ payload: {} })
  })

  it('reads JSON text with whitespace around its one object', () => {
    expect(directCallEnvelope(read, { payload: ' {"key":"a"}\n\t' })).toEqual({
      payload: { key: 'a' },
    })
  })

  // The harness refused these calls: they show as the model wrote them.
  it('leaves a call whose payload is no object the harness ran', () => {
    for (const payload of [
      'not json',
      '{"key":"a"}},"rest":1}',
      '{"key":"a"} trailing',
      '[1]',
      '"text"',
      '',
      null,
      7,
      true,
      ['a'],
    ]) {
      expect(directCallEnvelope(read, { description: 'd', payload })).toBeNull()
    }
  })

  // `JSON.parse` refuses what serde_json refuses: numbers JSON does not
  // spell, raw control characters inside a string, and other non-JSON text.
  it('leaves a payload whose text is not strict JSON', () => {
    for (const payload of [
      '{"n":NaN}',
      '{"n":Infinity}',
      '{"n":-Infinity}',
      '{"n":0x1F}',
      '{"n":01}',
      '{"n":+1}',
      '{"n":.5}',
      '{"n":1.}',
      '{"s":"a\u0001b"}',
      '{"s":"line\nbreak"}',
      '{"s":"tab\there"}',
      "{'s':'single'}",
      '{s:"bare key"}',
      '{"s":"a",}',
      '{"s":"a"} // note',
    ]) {
      expect(directCallEnvelope(read, { payload })).toBeNull()
    }
    // The escaped forms are JSON.
    expect(
      directCallEnvelope(read, { payload: '{"s":"line\\nbreak","n":-1.5e3}' }),
    ).toEqual({ payload: { s: 'line\nbreak', n: -1500 } })
  })

  it('leaves a payload that carries a degradation mark', () => {
    for (const marker of ['_partial', '_raw', '_invalid']) {
      for (const payload of [
        { key: 'a', [marker]: true },
        JSON.stringify({ key: 'a', [marker]: { error: 'e' } }),
      ]) {
        expect(
          directCallEnvelope(read, { description: 'd', payload }),
        ).toBeNull()
      }
    }
  })

  it("leaves the harness's own calls and the wrappers alone", () => {
    for (const functionId of [
      'harness::todo',
      'harness::set-description',
      'submit_result',
      'agent_call',
      'agent_trigger',
    ]) {
      expect(
        directCallEnvelope(functionId, {
          description: 'd',
          payload: { key: 'a' },
        }),
      ).toBeNull()
      expect(directCallEnvelope(functionId, { payload: '{}' })).toBeNull()
    }
  })

  it("leaves a real function's own arguments alone", () => {
    for (const args of [
      { description: 'a skill', name: 's' },
      { description: 'only a description' },
      { title: 't', payload: {} },
      { description: 'd', payload: {}, _partial: true },
      { function: 'a::b', payload: {} },
      ['payload'],
      'payload',
      null,
      undefined,
    ]) {
      expect(directCallEnvelope(read, args)).toBeNull()
    }
  })
})

describe('wrappedArguments', () => {
  it('is the payload, or the arguments beside function without one', () => {
    const envelope = { function: 'a::b', description: 'd', namespace: 'n' }
    expect(wrappedArguments({ ...envelope, path: 'x', all: true })).toEqual({
      path: 'x',
      all: true,
    })
    expect(wrappedArguments({ ...envelope, payload: { p: 1 }, q: 2 })).toEqual({
      p: 1,
    })
    expect(wrappedArguments({ ...envelope, payload: '{"p":1}' })).toEqual({
      p: 1,
    })
    expect(wrappedArguments({ ...envelope, payload: null, q: 2 })).toEqual({})
    expect(wrappedArguments(envelope)).toEqual({})
  })

  it('keeps a payload text that holds no object as written', () => {
    expect(wrappedArguments({ function: 'a::b', payload: 'x' })).toBe('x')
  })
})

describe('heldCall', () => {
  const long = 'é'.repeat(300)
  const cut = `${'é'.repeat(256)}…`
  const held = (input: unknown) => ({ functionId: 'notes::update', input })
  const kept = { functionId: 'notes::update', unresolvedTarget: false }

  it('keeps the written request when the gate only cut or masked it', () => {
    const written = {
      text: long,
      env: { TOKEN: 'abc', LANG: 'C' },
      tags: ['a', long, 1, null, true],
    }
    const excerpt = {
      tags: ['a', cut, 1, null, true],
      text: cut,
      env: { LANG: 'C', TOKEN: '<redacted>' },
    }
    expect(heldCall(held(excerpt), { input: written })).toEqual({
      ...kept,
      input: written,
    })
    expect(heldCall(held({}), { input: {} })).toEqual({ ...kept, input: {} })
  })

  it('adds the folder scope the harness stamps to the written request', () => {
    const fs_scope = { root: '/w', grants: ['/g'], boundary: 'workspace' }
    const record = held({ text: cut, fs_scope })
    const request = { ...kept, input: { text: long, fs_scope } }
    expect(heldCall(record, { input: { text: long } })).toEqual(request)
    // The same record can come again.
    expect(heldCall(record, request)).toEqual(request)
  })

  it("takes the gate's request when it differs, and keeps the written one", () => {
    const differ: [excerpt: unknown, written: unknown][] = [
      [{ path: 'b' }, { path: 'a' }],
      [{ path: 'a', all: true }, { path: 'a' }],
      [{ path: 'a' }, { path: 'a', all: true }],
      [{ paths: 'a' }, { path: 'a' }],
      [{ n: 1 }, { n: '1' }],
      [{ paths: ['a'] }, { paths: ['a', 'b'] }],
      [{ paths: ['a'] }, { paths: { 0: 'a' } }],
      // Cut, but not from what was written.
      [{ text: cut }, { text: `x${long}` }],
      // As long as a cut value, but not cut.
      [{ text: `${'é'.repeat(255)}…` }, { text: long }],
      // The model wrote a folder scope; the harness sends its own.
      [{ fs_scope: { root: '/w' } }, { fs_scope: { root: '/a' } }],
      // Written in another place: under another name, or in a JSON text.
      [{ text: cut }, { body: long }],
      [{ token: '<redacted>' }, { key: 'a' }],
      [{ note: { text: cut } }, { note: JSON.stringify({ text: long }) }],
      [{ note: { text: cut } }, { text: long }],
      // A name every object inherits is not an argument of this one.
      [{ toString: '<redacted>' }, { path: 'a' }],
      ['<max-depth>', { path: 'a' }],
    ]
    for (const [excerpt, written] of differ) {
      expect(heldCall(held(excerpt), { input: written })).toEqual({
        ...kept,
        input: excerpt,
        inputExcerpt: true,
        writtenInput: written,
      })
    }
  })

  it('puts a value the gate cut or masked back from the same place', () => {
    const merged: [excerpt: unknown, written: unknown, input: unknown][] = [
      // One value differs, the others are the written ones.
      [
        { body: cut, tags: [cut, 'b'], token: '<redacted>', n: 2 },
        { body: long, tags: [long, 'b'], token: 'abc', n: 1 },
        { body: long, tags: [long, 'b'], token: 'abc', n: 2 },
      ],
      // The folder scope the harness adds stays with the rest it changed.
      [
        { body: cut, n: 1, fs_scope: { root: '/w' } },
        { body: long, n: '1' },
        { body: long, n: 1, fs_scope: { root: '/w' } },
      ],
      // Only what the gate's text starts is put back.
      [
        { body: cut, n: [cut, 1] },
        { body: `x${long}`, n: [long] },
        { body: cut, n: [long, 1] },
      ],
    ]
    for (const [excerpt, written, input] of merged) {
      expect(heldCall(held(excerpt), { input: written })).toMatchObject({
        input,
        inputExcerpt: true,
      })
    }
  })

  /* The transcript doesn't say which part of such arguments was sent. */
  it("shows the gate's copy as it is when the arguments read two ways", () => {
    const excerpt = { text: cut, token: '<redacted>' }
    const sent = { text: long, token: 'a' }
    for (const writtenInput of [
      { n: 1, payload: sent },
      { payload: sent },
      { function: 'notes::update', ...sent },
      { ...sent, payload: { n: 1 } },
      { ...sent, payload: JSON.stringify(sent) },
    ]) {
      for (const input of [writtenInput, sent]) {
        expect(heldCall(held(excerpt), { input, writtenInput })).toEqual({
          ...kept,
          input: excerpt,
          inputExcerpt: true,
          writtenInput,
        })
      }
    }
  })

  it('changes nothing when the same record comes again', () => {
    const written = { text: long, n: '1' }
    const excerpt = { text: cut, n: 1 }
    for (const row of [
      { input: undefined },
      { input: written },
      { input: written, writtenInput: { ...written, payload: {} } },
      { input: { ...written, _streaming: 'é' } },
    ]) {
      const first = { ...row, ...heldCall(held(excerpt), row) }
      const again = { ...first, ...heldCall(held(excerpt), first) }
      expect(again).toEqual(first)
    }
  })

  it("never calls the gate's own copy the written request", () => {
    const row = { input: { n: 1 }, inputExcerpt: true }
    expect(heldCall(held({ n: 2 }), row).writtenInput).toBeUndefined()
    const known = { ...row, writtenInput: { n: '1' } }
    expect(heldCall(held({ n: 2 }), known).writtenInput).toEqual({ n: '1' })
  })

  it("takes the gate's request when the written one is not known", () => {
    const rows = [
      undefined,
      { input: undefined },
      // Still being written, or with an argument of that name: the text there
      // can be only a start of the one sent.
      { input: { path: 'é'.repeat(260), _streaming: 'é' } },
    ]
    for (const row of rows) {
      for (const excerpt of [{}, { path: 'a' }, { path: cut }, '<redacted>']) {
        expect(heldCall(held(excerpt), row)).toEqual({
          ...kept,
          input: excerpt,
          inputExcerpt: true,
          writtenInput: row?.input,
        })
      }
    }
  })
})
