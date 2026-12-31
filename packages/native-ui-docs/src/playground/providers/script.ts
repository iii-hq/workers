import { sleep } from '../loop'
import { toWire } from '../names'
import type { Run, WrittenReply } from '../runs'
import type { Delta, Provider, Reply } from '../types'

/** What the written model says when it is asked something nobody wrote an answer for. */
const BEYOND: WrittenReply = {
  text: 'My part of this run was written in advance, and this isn’t in it. Connect a key of yours and ask again: a real model takes it from here.',
}

/** The model side of a written run: the same deltas a provider streams, at a pace one can watch. */
export function script(run: Run, pace = 1): Provider {
  return {
    id: 'script',
    title: 'A written run',
    models: async () => ['written in advance'],
    async chat({ entries, system }, on, signal): Promise<Reply> {
      // Which ask this is, and how many replies it had: the transcript says it, so a retry says the same.
      const said = entries.filter((e) => e.role === 'user')
      const since = entries.slice(entries.lastIndexOf(said[said.length - 1])).filter((e) => e.role === 'assistant')
      const ask = run.asks.find((a) => a.ask === said[said.length - 1]?.text)
      const reply = ask?.replies[since.length] ?? BEYOND
      const calls = (reply.calls ?? []).map((c, i) => ({ id: `call-${entries.length}-${i}`, fn: c.fn, input: c.input }))

      const stream = async (text: string, size: number, wait: number, to: (piece: string) => Delta) => {
        for (let at = 0; at < text.length; at += size) {
          signal.throwIfAborted()
          on(to(text.slice(at, at + size)))
          if (pace) await sleep(wait * pace, signal)
        }
      }
      if (pace) await sleep(500 * pace, signal)
      if (reply.thinking) await stream(reply.thinking, 5, 22, (text) => ({ kind: 'thinking', text }))
      if (reply.text) await stream(reply.text, 3, 24, (text) => ({ kind: 'text', text }))
      for (const [index, c] of calls.entries()) {
        on({ kind: 'call', index, fn: c.fn, json: '' })
        const json = JSON.stringify(c.input)
        // A whole app in about six seconds, however long it is.
        await stream(json, Math.max(6, Math.ceil(json.length / 260)), 22, (piece) => ({
          kind: 'call',
          index,
          json: piece,
        }))
      }
      const output = [reply.thinking, reply.text, ...calls.map((c) => toWire(c.fn) + JSON.stringify(c.input))]
      return {
        text: reply.text ?? '',
        thinking: reply.thinking ?? '',
        calls,
        raw: null,
        stop: calls.length ? 'calls' : 'end',
        // Nobody counted: about four characters a token, so the trace has the size of the real thing.
        usage: {
          input: Math.round((system.length + JSON.stringify(entries).length) / 4),
          cached: 0,
          output: Math.round(output.join('').length / 4),
        },
      }
    },
  }
}
