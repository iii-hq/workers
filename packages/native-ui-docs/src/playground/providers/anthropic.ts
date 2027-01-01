import type { Beta } from '@anthropic-ai/sdk/resources/beta'
import { fromWire, toWire } from '../names'
import { type Entry, type Provider, type Reply, readOf, type Stop } from '../types'
import { failure } from './failure'

const FIRST = ['claude-opus-5-6', 'claude-sonnet-5-6', 'claude-haiku-5-5', 'claude-fable-5-2']

/** The transcript as Messages. Results and what was said meanwhile share a user turn. */
function messages(entries: Entry[]): Beta.Messages.BetaMessageParam[] {
  const out: Beta.Messages.BetaMessageParam[] = []
  const user = (blocks: Beta.Messages.BetaContentBlockParam[]) => {
    const last = out.at(-1)
    if (last?.role === 'user' && Array.isArray(last.content)) last.content.push(...blocks)
    else out.push({ role: 'user', content: blocks })
  }
  /** Calls of the last reply that have no answer yet. */
  let open: string[] = []
  const answer = (results: { id: string; text: string; failed: boolean }[]) =>
    user(results.map((r) => ({ type: 'tool_result', tool_use_id: r.id, content: r.text, is_error: r.failed })))
  for (const e of entries) {
    if (e.role === 'assistant') {
      const content = e.raw as Beta.Messages.BetaContentBlock[]
      if (!content.length) continue
      out.push({ role: 'assistant', content })
      open = content.flatMap((b) => (b.type === 'tool_use' ? [b.id] : []))
      continue
    }
    if (e.role === 'function') answer(e.results)
    // A reply that a fallback finished can hold a call of the model that declined, which never ran.
    else if (open.length) answer(open.map((id) => ({ id, text: 'This call did not run.', failed: true })))
    open = []
    if (e.role === 'user') user([{ type: 'text', text: readOf(e) }])
  }
  return out
}

export async function anthropic(key: string): Promise<Provider> {
  const { default: Anthropic } = await import('@anthropic-ai/sdk')
  // The visitor's own key, in the visitor's own browser. The loop does the retries, where they can be seen.
  const client = new Anthropic({ apiKey: key, dangerouslyAllowBrowser: true, maxRetries: 0 })
  return {
    id: 'anthropic',
    title: 'Anthropic',
    async models(signal) {
      try {
        const page = await client.models.list({ limit: 100 }, { signal })
        const ids = page.data.map((m) => m.id)
        return [...FIRST.filter((id) => ids.includes(id)), ...ids.filter((id) => !FIRST.includes(id))]
      } catch (err) {
        throw failure(err)
      }
    },
    async chat(request, on, signal): Promise<Reply> {
      try {
        const stream = client.beta.messages.stream(
          {
            model: request.model,
            max_tokens: 64_000,
            thinking: { type: 'adaptive', display: 'summarized' },
            output_config: { effort: request.effort },
            // A refusal goes on with the model the API has for it, in the same call.
            betas: ['server-side-fallback-2026-07-01'],
            fallbacks: 'default',
            system: [{ type: 'text', text: request.system, cache_control: { type: 'ephemeral' } }],
            cache_control: { type: 'ephemeral' },
            tools: request.functions.map((f) => ({
              name: toWire(f.id),
              description: f.description,
              input_schema: f.input,
              eager_input_streaming: true,
            })),
            messages: messages(request.entries),
          },
          { signal },
        )
        const index = new Map<number, number>()
        for await (const event of stream) {
          if (event.type === 'content_block_start' && event.content_block.type === 'tool_use') {
            index.set(event.index, index.size)
            on({ kind: 'call', index: index.size - 1, fn: fromWire(event.content_block.name), json: '' })
          } else if (event.type === 'content_block_delta') {
            const d = event.delta
            if (d.type === 'text_delta') on({ kind: 'text', text: d.text })
            else if (d.type === 'thinking_delta' && d.thinking) on({ kind: 'thinking', text: d.thinking })
            else if (d.type === 'input_json_delta')
              on({ kind: 'call', index: index.get(event.index) ?? 0, json: d.partial_json })
          }
        }
        return replyOf(await stream.finalMessage())
      } catch (err) {
        throw failure(err)
      }
    },
  }
}

const STOP: Record<string, Stop> = { tool_use: 'calls', max_tokens: 'length', refusal: 'refusal' }

export function replyOf(message: Beta.Messages.BetaMessage): Reply {
  const said = message.content.flatMap((b) => (b.type === 'text' ? [b.text] : []))
  const thought = message.content.flatMap((b) => (b.type === 'thinking' ? [b.thinking] : []))
  const { usage } = message
  const cached = usage.cache_read_input_tokens ?? 0
  return {
    text: said.join('\n\n'),
    thinking: thought.join('\n\n'),
    calls: message.content.flatMap((b) =>
      b.type === 'tool_use' ? [{ id: b.id, fn: fromWire(b.name), input: b.input }] : [],
    ),
    raw: message.content,
    stop: STOP[message.stop_reason ?? ''] ?? 'end',
    usage: {
      input: usage.input_tokens + cached + (usage.cache_creation_input_tokens ?? 0),
      cached,
      output: usage.output_tokens,
    },
  }
}
