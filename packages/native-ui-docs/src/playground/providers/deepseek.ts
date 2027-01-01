import type { ChatCompletionChunk, ChatCompletionMessageParam } from 'openai/resources/chat/completions'
import { fromWire, toWire } from '../names'
import { type Entry, type Provider, ProviderError, type Reply, readOf, type Stop } from '../types'
import { failure } from './failure'
import { parseInput } from './openai'

export const DEEPSEEK_URL = 'https://api.deepseek.com'
/** DeepSeek's own fields: what it thought comes beside the text, and goes back with the calls it led to. */
type Thinking = { reasoning_content?: string | null }

function messages(system: string, entries: Entry[]): ChatCompletionMessageParam[] {
  const out: ChatCompletionMessageParam[] = [{ role: 'system', content: system }]
  for (const e of entries) {
    if (e.role === 'user') out.push({ role: 'user', content: readOf(e) })
    else if (e.role === 'assistant') out.push(e.raw as ChatCompletionMessageParam)
    else for (const r of e.results) out.push({ role: 'tool', tool_call_id: r.id, content: r.text })
  }
  return out
}

export async function deepseek(key: string): Promise<Provider> {
  const { default: OpenAI } = await import('openai')
  const client = new OpenAI({ apiKey: key, baseURL: DEEPSEEK_URL, dangerouslyAllowBrowser: true, maxRetries: 0 })
  return {
    id: 'deepseek',
    title: 'DeepSeek',
    async models(signal) {
      try {
        const page = await client.models.list({ signal })
        const ids = page.data.map((m) => m.id)
        // The stronger ones first; a "flash" is the quick one.
        return [...ids.filter((id) => !/flash|lite/.test(id)), ...ids.filter((id) => /flash|lite/.test(id))]
      } catch (err) {
        throw failure(err)
      }
    },
    async chat(request, on, signal): Promise<Reply> {
      try {
        const stream = await client.chat.completions.create(
          {
            model: request.model,
            max_tokens: 32_000,
            messages: messages(request.system, request.entries),
            tools: request.functions.map((f) => ({
              type: 'function',
              function: {
                name: toWire(f.id),
                description: f.description,
                parameters: f.input as unknown as Record<string, unknown>,
              },
            })),
            stream: true,
            stream_options: { include_usage: true },
          },
          { signal },
        )
        const reply = new ChatReply()
        for await (const chunk of stream) for (const delta of reply.add(chunk)) on(delta)
        return reply.whole()
      } catch (err) {
        throw failure(err)
      }
    },
  }
}

const STOP: Record<string, Stop> = { tool_calls: 'calls', length: 'length', content_filter: 'refusal' }

/** Puts the chunks of a chat completion together. */
export class ChatReply {
  private text = ''
  private thinking = ''
  private calls: { id: string; name: string; json: string }[] = []
  private finish: string | null = null
  private usage: ChatCompletionChunk['usage'] = null

  add(chunk: ChatCompletionChunk) {
    const out: Parameters<Parameters<Provider['chat']>[1]>[0][] = []
    if (chunk.usage) this.usage = chunk.usage
    const choice = chunk.choices[0]
    if (!choice) return out
    const delta = choice.delta as ChatCompletionChunk.Choice.Delta & Thinking
    if (delta.reasoning_content) {
      this.thinking += delta.reasoning_content
      out.push({ kind: 'thinking', text: delta.reasoning_content })
    }
    if (delta.content) {
      this.text += delta.content
      out.push({ kind: 'text', text: delta.content })
    }
    for (const c of delta.tool_calls ?? []) {
      this.calls[c.index] ??= { id: c.id ?? `call_${c.index}`, name: '', json: '' }
      const call = this.calls[c.index]
      const first = !call.name && c.function?.name
      if (c.function?.name) call.name = c.function.name
      call.json += c.function?.arguments ?? ''
      out.push({
        kind: 'call',
        index: c.index,
        fn: first ? fromWire(call.name) : undefined,
        json: c.function?.arguments ?? '',
      })
    }
    if (choice.finish_reason) this.finish = choice.finish_reason
    return out
  }

  whole(): Reply {
    if (!this.finish) throw new ProviderError('network', 'the reply ended before it was whole')
    const calls = this.calls.filter(Boolean)
    return {
      text: this.text,
      thinking: this.thinking,
      calls: calls.map((c) => ({ id: c.id, fn: fromWire(c.name), input: parseInput(c.json) })),
      raw: {
        role: 'assistant',
        content: this.text || null,
        ...(this.thinking ? { reasoning_content: this.thinking } : {}),
        ...(calls.length
          ? {
              tool_calls: calls.map((c) => ({
                id: c.id,
                type: 'function',
                function: { name: c.name, arguments: c.json },
              })),
            }
          : {}),
      },
      // Some models end with a plain stop after whole calls.
      stop: STOP[this.finish] ?? (calls.length ? 'calls' : 'end'),
      usage: {
        input: this.usage?.prompt_tokens ?? 0,
        cached: this.usage?.prompt_tokens_details?.cached_tokens ?? 0,
        output: this.usage?.completion_tokens ?? 0,
      },
    }
  }
}
