/** Which chat taught what, and where it is told. */

import type { FlowLink, FlowNode } from '@iii-dev/native-ui'
import type { Memory } from './api'
import type { Place } from './places'

interface Learnt {
  kind: string
  key: string
  bank: string
}

export interface Taught {
  columns: [FlowNode[], FlowNode[]]
  links: FlowLink[]
}

/** The chats that taught most have a box of their own; the rest share one. */
const CHATS = 7
const YOU = 'chat:you'
const REST = 'chat:rest'

/** Which chat a memory came from: by its title, as a person knows it. */
const chat = (m: Memory | null): string => (m ? (m.session ? (m.title ? `chat ${m.title}` : REST) : YOU) : REST)

export function flowOf(
  lines: readonly Learnt[],
  memory: (key: string) => Memory | null,
  places: readonly Place[],
): Taught {
  const learnt = lines.filter((l) => l.kind === 'learnt').map((l) => ({ bank: l.bank, chat: chat(memory(l.key)) }))
  const by = new Map<string, number>()
  for (const l of learnt) by.set(l.chat, (by.get(l.chat) ?? 0) + 1)
  const own = new Set(
    [...by]
      .filter(([id]) => id !== REST)
      .sort((a, b) => b[1] - a[1])
      .slice(0, CHATS)
      .map(([id]) => id),
  )
  const from = (l: { chat: string }): string => (own.has(l.chat) ? l.chat : REST)
  const links = new Map<string, FlowLink & { value: number }>()
  const [left, right] = [new Map<string, number>(), new Map<string, number>()]
  for (const l of learnt) {
    const to = `place ${l.bank}`
    const link = links.get(`${from(l)} ${to}`) ?? {
      from: from(l),
      to,
      value: 0,
      hue: places.find((p) => p.bank === l.bank)?.hue,
    }
    link.value++
    links.set(`${from(l)} ${to}`, link)
    left.set(from(l), (left.get(from(l)) ?? 0) + 1)
    right.set(to, (right.get(to) ?? 0) + 1)
  }
  const name = (id: string) => (id === YOU ? 'You told it' : id === REST ? 'Other chats' : id.slice('chat '.length))
  return {
    columns: [
      [...left]
        .sort((a, b) => Number(a[0] === REST) - Number(b[0] === REST) || b[1] - a[1])
        .map(([id, n]) => ({ id, label: name(id), detail: String(n) })),
      places.flatMap((p) => {
        const n = right.get(`place ${p.bank}`)
        return n ? [{ id: `place ${p.bank}`, label: p.name, detail: String(n) }] : []
      }),
    ],
    links: [...links.values()],
  }
}

/** Whether a line went through the box picked. */
export function inFlow(l: Learnt, node: string, flow: Taught, memory: (key: string) => Memory | null): boolean {
  if (node.startsWith('place ')) return node === `place ${l.bank}`
  if (l.kind !== 'learnt') return false
  const id = chat(memory(l.key))
  return node === (flow.columns[0].some((c) => c.id === id) ? id : REST)
}
