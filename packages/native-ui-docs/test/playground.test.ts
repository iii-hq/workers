/**
 * The playground's harness: the written runs through the real compiler and the real VM (QuickJS in WebAssembly),
 * what the loop does when a provider is busy, a person stops it or says something meanwhile, and where a key goes.
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import { exampleById } from '@/lib/examples'
import { IDEAS } from '@/lib/ideas'
import type { Desk } from '@/playground/functions'
import { systemPrompt } from '@/playground/guide'
import type { Lab } from '@/playground/lab'
import { Harness, MAX_STEPS, type SessionState } from '@/playground/loop'
import { partialString } from '@/playground/names'
import { anthropic } from '@/playground/providers/anthropic'
import { deepseek } from '@/playground/providers/deepseek'
import { openai, rankOpenai } from '@/playground/providers/openai'
import { script } from '@/playground/providers/script'
import { RUNS } from '@/playground/runs'
import { type Provider, ProviderError, type Reply } from '@/playground/types'
// @ts-expect-error: plain JavaScript
import { checkBundle } from '../lab/check.mjs'
// @ts-expect-error: plain JavaScript
import { CompileError, compileApp } from '../lab/compile.mjs'
// @ts-expect-error: plain JavaScript
import { buildRuntime, NS } from '../scripts/build-lab.mjs'

const catalog = (await import('@iii-dev/native-ui/catalog.json')).default
const { runtime, names } = await buildRuntime()

/** What lab/worker.mjs does, without the worker. */
const lab: Lab = {
  async check(source, theme) {
    try {
      const { bundle, warnings } = compileApp(source, { catalog, runtime, sdkNames: names })
      const checked = await checkBundle(bundle, { ns: NS, env: { theme } })
      return { ...checked, stage: 'run', bundle, warnings: [...warnings, ...checked.warnings], ms: 1 }
    } catch (err) {
      if (!(err instanceof CompileError)) throw err
      return {
        ok: false,
        stage: 'compile',
        problems: (err as { problems: string[] }).problems,
        warnings: [],
        outline: '',
        nodes: 0,
        ms: 1,
      }
    }
  },
  dispose() {},
}
const quick: Lab = {
  check: async () => ({
    ok: true,
    stage: 'run',
    bundle: '',
    problems: [],
    warnings: [],
    outline: 'Page',
    nodes: 1,
    ms: 1,
  }),
  dispose() {},
}

function session(provider: Provider, use: Lab = quick) {
  const states: SessionState[] = []
  const checks: boolean[] = []
  const desk: Desk = {
    title: '',
    source: '',
    lab: use,
    theme: () => 'light',
    onChecked: (_title, _source, checked) => checks.push(checked.ok),
  }
  const harness = new Harness({
    provider,
    model: 'a-model',
    effort: 'medium',
    desk,
    system: async () => 'the guide',
    onState: (s) => states.push(s),
    waits: [1, 1, 1],
  })
  return { harness, desk, states, checks }
}

const reply = (patch: Partial<Reply>): Reply => ({
  text: '',
  thinking: '',
  calls: [],
  raw: null,
  stop: patch.calls?.length ? 'calls' : 'end',
  usage: { input: 10, cached: 0, output: 1 },
  ...patch,
})
const provider = (chat: Provider['chat']): Provider => ({ id: 'script', title: '', models: async () => [], chat })

describe('the written runs', () => {
  it('there is one for every idea', () => {
    expect(Object.keys(RUNS).sort()).toEqual(IDEAS.map((i) => i.title).sort())
  })

  for (const [title, make] of Object.entries(RUNS)) {
    it(`${title}: ends on its example, through the mistakes it says it makes`, async () => {
      const run = make()
      const { harness, desk, checks } = session(script(run, 0), lab)
      const drafts = run.asks[0].replies.filter((r) => r.calls?.some((c) => c.fn.startsWith('app::')))
      await harness.send(run.asks[0].ask)
      expect(harness.state.problem).toBeNull()
      expect(harness.state.status).toBe('done')
      // Wrong until the last try, which the written model reacts to.
      expect(checks).toEqual(drafts.map((_, i) => i === drafts.length - 1))
      await harness.send(run.asks[1].ask)
      expect(harness.state.status).toBe('done')
      expect(checks.at(-1)).toBe(true)
      expect(desk.source).toBe(exampleById(`play-${run.id}`)?.source)
      expect(harness.state.hops.every((h) => h.ms !== null)).toBe(true)
    }, 60_000)
  }

  it('says so when it is asked for something nobody wrote', async () => {
    const { harness } = session(script(RUNS['An aquarium'](), 0), lab)
    await harness.send('A chess club')
    expect(harness.state.entries.at(-1)).toMatchObject({ role: 'assistant' })
    expect(JSON.stringify(harness.state.entries.at(-1))).toContain('Connect a key of yours')
  })
})

describe('the loop', () => {
  it('goes generate, dispatch, generate, in the order the harness does', async () => {
    let step = 0
    const { harness } = session(
      provider(async () =>
        step++
          ? reply({ text: 'Here.' })
          : reply({ calls: [{ id: 'a', fn: 'app::write', input: { title: 'T', source: 'x' } }] }),
      ),
    )
    await harness.send('Build it')
    expect(harness.state.hops.map((h) => h.fn)).toEqual([
      'harness::send',
      'session::append',
      'context::assemble',
      'router::chat',
      'session::append',
      'app::write',
      'session::append',
      'context::assemble',
      'router::chat',
      'session::append',
      'harness::on-turn-completed',
    ])
    expect(harness.state.entries.map((e) => e.role)).toEqual(['user', 'assistant', 'function', 'assistant'])
    expect(harness.state.usage).toEqual({ input: 20, cached: 0, output: 2 })
  })

  it('asks a busy provider again, says it waits, and gives up after the last wait', async () => {
    let tries = 0
    const busy = provider(async () => {
      if (++tries < 3) throw new ProviderError('busy', 'Overloaded')
      return reply({ text: 'Here.' })
    })
    const once = session(busy)
    await once.harness.send('Hello')
    expect(once.harness.state.status).toBe('done')
    expect(once.states.some((s) => s.status === 'waiting' && s.problem?.text === 'Overloaded')).toBe(true)
    // One reply in the transcript, whatever it took.
    expect(once.harness.state.entries).toHaveLength(2)

    const never = session(
      provider(async () => {
        throw new ProviderError('busy', 'Overloaded')
      }),
    )
    await never.harness.send('Hello')
    expect(never.harness.state).toMatchObject({ status: 'failed', problem: { kind: 'busy' } })
    expect(never.harness.state.hops.filter((h) => h.fn === 'router::chat')).toHaveLength(4)
  })

  it('does not ask again with a key that was refused', async () => {
    let tries = 0
    const { harness } = session(
      provider(async () => {
        tries++
        throw new ProviderError('key', 'invalid x-api-key')
      }),
    )
    await harness.send('Hello')
    expect(tries).toBe(1)
    expect(harness.state).toMatchObject({ status: 'failed', problem: { kind: 'key' } })
  })

  it('stops at once, and answers the calls it did not run', async () => {
    const { harness } = session(
      provider(async () => {
        queueMicrotask(() => harness.stop())
        await new Promise((r) => setTimeout(r, 5))
        return reply({ calls: [{ id: 'a', fn: 'app::write', input: { title: 'T', source: 'x' } }] })
      }),
    )
    await harness.send('Build it')
    expect(harness.state.status).toBe('stopped')
    expect(harness.running).toBe(false)
    // The session is whole: a call in it has its answer.
    const asked = harness.state.entries.flatMap((e) => (e.role === 'assistant' ? e.calls.map((c) => c.id) : []))
    const answered = harness.state.entries.flatMap((e) => (e.role === 'function' ? e.results.map((r) => r.id) : []))
    expect(answered).toEqual(asked)
  })

  it('folds what is said meanwhile into the turn', async () => {
    let step = 0
    const { harness } = session(
      provider(async ({ entries }) => {
        if (!step++) {
          await harness.send('In green, please')
          return reply({ text: 'Done.' })
        }
        expect(entries.at(-1)).toMatchObject({ role: 'user', text: 'In green, please' })
        return reply({ text: 'Green it is.' })
      }),
    )
    await harness.send('Build it')
    expect(harness.state.entries.map((e) => e.role)).toEqual(['user', 'assistant', 'user', 'assistant'])
    expect(harness.state.hops.filter((h) => h.fn === 'harness::on-turn-completed')).toHaveLength(1)
  })

  it('refuses a function it was not given, and stops a model that never ends', async () => {
    const { harness } = session(provider(async () => reply({ calls: [{ id: 'a', fn: 'shell::run', input: {} }] })))
    await harness.send('Build it')
    expect(harness.state).toMatchObject({ status: 'failed', problem: { kind: 'steps' } })
    expect(harness.state.hops.filter((h) => h.fn === 'router::chat')).toHaveLength(MAX_STEPS)
    const results = harness.state.entries.flatMap((e) => (e.role === 'function' ? e.results : []))
    expect(results.every((r) => r.failed && r.text.includes('not allowed'))).toBe(true)
  })

  it('runs no call of a reply that was cut', async () => {
    const { harness, checks } = session(
      provider(async () =>
        reply({ stop: 'length', calls: [{ id: 'a', fn: 'app::write', input: { title: 'T', source: 'x' } }] }),
      ),
    )
    await harness.send('Build it')
    expect(harness.state).toMatchObject({ status: 'failed', problem: { kind: 'length' } })
    expect(checks).toEqual([])
  })
})

describe('the functions', () => {
  it('app::edit changes nothing unless every piece is there once', async () => {
    let step = 0
    const { harness, desk } = session(
      provider(async () => {
        step++
        if (step === 1)
          return reply({ calls: [{ id: 'a', fn: 'app::write', input: { title: 'T', source: 'one two two' } }] })
        const edits = [
          { find: 'one', replace: '1' },
          { find: 'two', replace: '$&' },
        ]
        if (step === 2) return reply({ calls: [{ id: 'b', fn: 'app::edit', input: { edits } }] })
        if (step === 3)
          return reply({
            calls: [{ id: 'c', fn: 'app::edit', input: { edits: [{ find: 'one', replace: "$& and $'" }] } }],
          })
        return reply({ text: 'Done' })
      }),
    )
    await harness.send('Go')
    const results = harness.state.entries.flatMap((e) => (e.role === 'function' ? e.results : []))
    expect(results.map((r) => r.failed)).toEqual([false, true, false])
    expect(results[1].text).toContain('2 times')
    expect(desk.source).toBe("$& and $' two two")
  })
})

describe('where a key goes', () => {
  const KEY = 'sk-test-0123456789-not-a-key'
  const seen: { url: string; headers: Headers; body: string }[] = []

  /** Answers each request with the next of `bodies`. */
  const answer = (bodies: string[], type: string) => {
    vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
      const request = input instanceof Request ? input : null
      seen.push({
        url: String(request?.url ?? input),
        headers: new Headers(init?.headers ?? request?.headers),
        body: String(init?.body ?? ''),
      })
      return new Response(bodies[seen.length - 1], { headers: { 'content-type': type } })
    })
  }
  const events = (list: { type: string }[]) =>
    list.map((e) => `event: ${e.type}\ndata: ${JSON.stringify(e)}\n\n`).join('')

  afterEach(() => {
    vi.unstubAllGlobals()
    seen.length = 0
  })

  /** A turn of one call, against a provider whose answers are `first` and then `second`. */
  async function turn(make: (key: string) => Promise<Provider>, first: string, second: string) {
    answer([first, second], 'text/event-stream')
    const { harness, states } = session(await make(KEY))
    await harness.send('Build it')
    expect(harness.state.problem).toBeNull()
    expect(harness.state.status).toBe('done')
    expect(seen).toHaveLength(2)
    for (const s of seen) {
      expect(s.headers.get('authorization')).toBe(`Bearer ${KEY}`)
      expect(s.url + s.body).not.toContain(KEY)
    }
    // Nor is it in anything the page could show or keep.
    expect(JSON.stringify(states)).not.toContain(KEY)
    return { harness, states, bodies: seen.map((s) => JSON.parse(s.body)), hosts: seen.map((s) => new URL(s.url).host) }
  }

  it('Anthropic: to api.anthropic.com, with the blocks of a reply sent back as they came', async () => {
    const start = (n: number) => ({
      type: 'message_start',
      message: {
        id: `msg_${n}`,
        type: 'message',
        role: 'assistant',
        model: 'claude-opus-5-6',
        content: [],
        stop_reason: null,
        stop_sequence: null,
        usage: { input_tokens: 100, cache_read_input_tokens: 40, cache_creation_input_tokens: 0, output_tokens: 1 },
      },
    })
    const end = (stop: string) => [
      { type: 'message_delta', delta: { stop_reason: stop, stop_sequence: null }, usage: { output_tokens: 30 } },
      { type: 'message_stop' },
    ]
    const { harness, states, bodies, hosts } = await turn(
      anthropic,
      events([
        start(1),
        {
          type: 'content_block_start',
          index: 0,
          content_block: { type: 'thinking', thinking: '', signature: '' },
        } as never,
        { type: 'content_block_delta', index: 0, delta: { type: 'signature_delta', signature: 'sealed' } } as never,
        { type: 'content_block_stop', index: 0 } as never,
        {
          type: 'content_block_start',
          index: 1,
          content_block: { type: 'tool_use', id: 'toolu_1', name: 'app__write', input: {} },
        } as never,
        {
          type: 'content_block_delta',
          index: 1,
          delta: { type: 'input_json_delta', partial_json: '{"title":"T","sour' },
        } as never,
        {
          type: 'content_block_delta',
          index: 1,
          delta: { type: 'input_json_delta', partial_json: 'ce":"x"}' },
        } as never,
        { type: 'content_block_stop', index: 1 } as never,
        ...end('tool_use'),
      ]),
      events([
        start(2),
        { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } } as never,
        { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'Here.' } } as never,
        { type: 'content_block_stop', index: 0 } as never,
        ...end('end_turn'),
      ]),
    )
    expect(new Set(hosts)).toEqual(new Set(['api.anthropic.com']))
    expect(seen[0].headers.get('anthropic-dangerous-direct-browser-access')).toBe('true')
    expect(bodies[0].tools.map((t: { name: string }) => t.name)).toEqual(['app__write', 'app__edit', 'docs__read'])
    expect(bodies[1].messages[1].content).toMatchObject([
      { type: 'thinking', signature: 'sealed' },
      { type: 'tool_use', id: 'toolu_1', input: { title: 'T', source: 'x' } },
    ])
    expect(bodies[1].messages[2].content[0]).toMatchObject({
      type: 'tool_result',
      tool_use_id: 'toolu_1',
      is_error: false,
    })
    expect(harness.state.usage).toEqual({ input: 280, cached: 80, output: 60 })
    expect(states.some((s) => s.draft?.calls[0]?.json === '{"title":"T","sour')).toBe(true)
  })

  it('OpenAI: to api.openai.com, asking it to keep nothing', async () => {
    const usage = { input_tokens: 10, input_tokens_details: { cached_tokens: 0 }, output_tokens: 5, total_tokens: 15 }
    const call = {
      type: 'function_call',
      id: 'fc_1',
      call_id: 'call_1',
      name: 'app__write',
      arguments: '{"title":"T","source":"x"}',
    }
    const said = {
      type: 'message',
      id: 'm_1',
      role: 'assistant',
      content: [{ type: 'output_text', text: 'Here.', annotations: [] }],
    }
    const { bodies, hosts } = await turn(
      openai,
      events([
        { type: 'response.output_item.added', output_index: 0, item: { ...call, arguments: '' } } as never,
        {
          type: 'response.function_call_arguments.delta',
          output_index: 0,
          item_id: 'fc_1',
          delta: call.arguments,
        } as never,
        { type: 'response.completed', response: { status: 'completed', output: [call], usage } } as never,
      ]),
      events([
        { type: 'response.output_text.delta', delta: 'Here.' } as never,
        { type: 'response.completed', response: { status: 'completed', output: [said], usage } } as never,
      ]),
    )
    expect(new Set(hosts)).toEqual(new Set(['api.openai.com']))
    expect(bodies[0].store).toBe(false)
    expect(bodies[1].input.slice(1)).toMatchObject([call, { type: 'function_call_output', call_id: 'call_1' }])
  })

  it('DeepSeek: to api.deepseek.com, with what it thought sent back beside its call', async () => {
    const chunk = (delta: object, finish: string | null = null) =>
      `data: ${JSON.stringify({ choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`
    const { bodies, hosts } = await turn(
      deepseek,
      [
        chunk({ role: 'assistant', reasoning_content: 'A write.' }),
        chunk({
          tool_calls: [
            { index: 0, id: 'c1', type: 'function', function: { name: 'app__write', arguments: '{"title":' } },
          ],
        }),
        chunk({ tool_calls: [{ index: 0, function: { arguments: '"T","source":"x"}' } }] }),
        chunk({}, 'tool_calls'),
        'data: [DONE]\n\n',
      ].join(''),
      [chunk({ content: 'Here.' }), chunk({}, 'stop'), 'data: [DONE]\n\n'].join(''),
    )
    expect(new Set(hosts)).toEqual(new Set(['api.deepseek.com']))
    expect(bodies[1].messages.slice(2)).toMatchObject([
      { role: 'assistant', reasoning_content: 'A write.', tool_calls: [{ id: 'c1' }] },
      { role: 'tool', tool_call_id: 'c1' },
    ])
  })

  it('a refused key is said as one, without it', async () => {
    vi.stubGlobal(
      'fetch',
      async () =>
        new Response(
          JSON.stringify({ type: 'error', error: { type: 'authentication_error', message: 'invalid x-api-key' } }),
          {
            status: 401,
            headers: { 'content-type': 'application/json' },
          },
        ),
    )
    for (const make of [anthropic, openai, deepseek]) {
      const err = await (await make(KEY)).models().catch((e) => e)
      expect(err).toBeInstanceOf(ProviderError)
      expect(err.kind).toBe('key')
      expect(`${err.message} ${JSON.stringify(err)}`).not.toContain(KEY)
    }
  })
})

describe('small things', () => {
  it('reads the start of a string in JSON that is still arriving', () => {
    const json = JSON.stringify({ title: 'A "b"', source: 'one\n\ttwo \\ é ✓' })
    expect(partialString(json, 'source')).toBe('one\n\ttwo \\ é ✓')
    expect(partialString('{"title":"T","source":"one\\', 'source')).toBe('one')
    expect(partialString('{"title":"T","source":"\\u00e', 'source')).toBe('')
    expect(partialString('{"title":"T"', 'source')).toBeNull()
  })

  it('offers the newest model of each family first', () => {
    expect(
      rankOpenai(['gpt-6-sol', 'whisper-1', 'gpt-6.1-sol', 'gpt-6.1-luna', 'gpt-5', 'gpt-6-sol-2026-01-01']),
    ).toEqual(['gpt-6.1-sol', 'gpt-6-sol', 'gpt-6.1-luna', 'gpt-5'])
  })

  it('tells the model what the components take, and leaves out what a browser does not draw', () => {
    const system = systemPrompt()
    expect(system).toContain('- Button { text: string, kind: buttonKind')
    expect(system).not.toContain('- Treemap {')
    // Its example is there, and the whole of it is short enough to send with every step.
    expect(system).toContain('defineApp({ catalog: 8, pages: { root: Root } })')
    expect(system.length).toBeLessThan(60_000)
  })
})
