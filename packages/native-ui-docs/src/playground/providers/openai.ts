import type {
  ResponseCreateParamsStreaming,
  ResponseInputItem,
  Response as Said,
} from 'openai/resources/responses/responses'
import { fromWire, toWire } from '../names'
import { type Entry, type Provider, ProviderError, type Reply, readOf } from '../types'
import { failure } from './failure'

/** The families worth offering, best first; the newest of each comes first. */
const FAMILIES = [
  /^gpt-[\d.]+-sol$/,
  /^gpt-[\d.]+-terra$/,
  /^gpt-[\d.]+-astra$/,
  /^gpt-[\d.]+-luna$/,
  /^gpt-[5-9][\d.]*$/,
]
const version = (id: string) => Number(/^gpt-([\d.]+)/.exec(id)?.[1] ?? 0)

export function rankOpenai(ids: string[]): string[] {
  return FAMILIES.flatMap((family) => ids.filter((id) => family.test(id)).sort((a, b) => version(b) - version(a)))
}

function input(entries: Entry[]): ResponseInputItem[] {
  return entries.flatMap((e): ResponseInputItem[] => {
    if (e.role === 'user') return [{ role: 'user', content: readOf(e) }]
    if (e.role === 'assistant') return e.raw as ResponseInputItem[]
    return e.results.map((r) => ({ type: 'function_call_output', call_id: r.id, output: r.text }))
  })
}

export async function openai(key: string): Promise<Provider> {
  const { default: OpenAI } = await import('openai')
  const client = new OpenAI({ apiKey: key, dangerouslyAllowBrowser: true, maxRetries: 0 })
  return {
    id: 'openai',
    title: 'OpenAI',
    async models(signal) {
      try {
        const page = await client.models.list({ signal })
        return rankOpenai(page.data.map((m) => m.id))
      } catch (err) {
        throw failure(err)
      }
    },
    async chat(request, on, signal): Promise<Reply> {
      try {
        const body: ResponseCreateParamsStreaming = {
          model: request.model,
          instructions: request.system,
          input: input(request.entries),
          tools: request.functions.map((f) => ({
            type: 'function',
            name: toWire(f.id),
            description: f.description,
            parameters: f.input as unknown as Record<string, unknown>,
            strict: false,
          })),
          // Nothing of the conversation stays at OpenAI: its reasoning comes back sealed and is sent again.
          store: false,
          include: ['reasoning.encrypted_content'],
          reasoning: { effort: request.effort },
          stream: true,
        }
        const stream = await client.responses.create(body, { signal })
        const index = new Map<number, number>()
        let done: Said | null = null
        for await (const event of stream) {
          if (event.type === 'response.output_text.delta') on({ kind: 'text', text: event.delta })
          else if (event.type === 'response.output_item.added' && event.item.type === 'function_call') {
            index.set(event.output_index, index.size)
            on({ kind: 'call', index: index.size - 1, fn: fromWire(event.item.name), json: '' })
          } else if (event.type === 'response.function_call_arguments.delta')
            on({ kind: 'call', index: index.get(event.output_index) ?? 0, json: event.delta })
          else if (event.type === 'response.completed' || event.type === 'response.incomplete') done = event.response
          else if (event.type === 'response.failed')
            throw new ProviderError('busy', event.response.error?.message ?? 'the model failed')
          else if (event.type === 'error') throw new ProviderError('busy', event.message)
        }
        if (!done) throw new ProviderError('network', 'the reply ended before it was whole')
        return replyOfOpenai(done)
      } catch (err) {
        throw failure(err)
      }
    },
  }
}

/** A call's input; one that is no JSON is said to the model as it came. */
export function parseInput(json: string): unknown {
  try {
    return JSON.parse(json || '{}')
  } catch {
    return { INVALID_JSON: json.slice(0, 400) }
  }
}

export function replyOfOpenai(response: Said): Reply {
  const calls = response.output.flatMap((item) =>
    item.type === 'function_call'
      ? [{ id: item.call_id, fn: fromWire(item.name), input: parseInput(item.arguments) }]
      : [],
  )
  const parts = response.output.flatMap((item) => (item.type === 'message' ? item.content : []))
  const refused = parts.some((c) => c.type === 'refusal')
  return {
    text: parts.map((c) => (c.type === 'output_text' ? c.text : c.refusal)).join('\n\n'),
    thinking: '',
    calls,
    raw: response.output,
    stop: response.status === 'incomplete' ? 'length' : refused ? 'refusal' : calls.length ? 'calls' : 'end',
    usage: {
      input: response.usage?.input_tokens ?? 0,
      cached: response.usage?.input_tokens_details?.cached_tokens ?? 0,
      output: response.usage?.output_tokens ?? 0,
    },
  }
}
