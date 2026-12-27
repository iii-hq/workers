/** A person who types with pauses, and an iii cloud that takes its time. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect } from 'vitest'
import type { Worker } from './fake'
import type { Json } from './world'

/** After a key the app sends what is in a field of a ValueView, and not before. */
export const TYPING = 300
/** What is typed next comes within the moment somebody thinks, or after it. */
export const PAUSES = [400, 1200]

type Path = (string | number)[]
/** What a ValueView shows; `path`: at that place of it. */
export const shown = (host: TestHost, tag: string, path: Path = []): unknown =>
  path.reduce<unknown>((v, k) => (v as Json)?.[k as string], (host.prop(tag, 'value') as unknown[])[0])
/** The one field of all, by its node: another one in its place would have no cursor and no keyboard. */
const same = (host: TestHost, tag: string) => host.findAll(tag).map((n) => n.id)

/** An answer that is on its way until its time has come. */
interface Late {
  due: number
  go: () => void
}
const late = new WeakMap<Worker, Late[]>()
/** iii cloud does it at once, or once its time has come (`end`); its answer comes after so long. */
export function slowly(
  w: Worker,
  fn: string,
  ms: number,
  { of = () => true, end = false }: { of?: (p: Json) => boolean; end?: boolean } = {},
): { most: () => number } {
  const was = w.more[fn]
  const all = late.get(w) ?? []
  late.set(w, all)
  let [now, most] = [0, 0]
  w.more[fn] = (p, host) => {
    if (!of(p)) return was(p, host)
    now++
    most = Math.max(most, now)
    const does = () => {
      try {
        return { gave: JSON.parse(JSON.stringify(was(p, host))) }
      } catch (error) {
        return { error }
      }
    }
    const did = end ? null : does()
    return new Promise((yes, no) => {
      const go = () => {
        now--
        const x = did ?? does()
        'error' in x ? no(x.error) : yes(x.gave)
      }
      all.push({ due: host.clock + ms, go })
    })
  }
  return { most: () => most }
}
/** Time goes by, with what comes in it. */
export async function pass(host: TestHost, w: Worker, ms: number): Promise<void> {
  const until = host.clock + ms
  for (;;) {
    const all = late.get(w) ?? []
    const next = [...all].sort((a, b) => a.due - b.due)[0]
    if (!next || next.due > until) break
    all.splice(all.indexOf(next), 1)
    await host.tick(Math.max(0, next.due - host.clock))
    next.go()
    await host.tick(0)
  }
  await host.tick(until - host.clock)
}

/** What the person has in the field after each key; the pauses take turns. */
export async function types(host: TestHost, w: Worker, tag: string, texts: readonly string[]): Promise<void> {
  const field = same(host, tag)
  expect(field, `one ${tag}`).toHaveLength(1)
  for (const [i, text] of texts.entries()) {
    await host.type(tag, text)
    await pass(host, w, PAUSES[i % 2])
    expect([same(host, tag), host.prop(tag, 'enabled') ?? true, host.prop(tag, 'value')], `after ${text}`).toEqual([
      field,
      true,
      text,
    ])
  }
}
/** `par`, `parc`, `parcel`: a word as it is typed. */
export const keys = (word: string): string[] => [...word].map((_, i) => word.slice(0, i + 1))

/**
 * The same in a ValueView, whose fields are the app's: one with the cursor has its own text whatever its value becomes,
 * tells of it after a moment without a key, and not when it is what the value is already.
 */
export async function edits(
  host: TestHost,
  w: Worker,
  tag: string,
  path: Path,
  values: readonly (string | number)[],
  pauses = PAUSES,
): Promise<void> {
  const field = same(host, tag)
  expect(field, `one ${tag}`).toHaveLength(1)
  for (const [i, value] of values.entries()) {
    await pass(host, w, TYPING)
    if (shown(host, tag, path) !== value) await host.edit(tag, path, value)
    const is = () => [same(host, tag), host.prop(tag, 'editable'), shown(host, tag, path)]
    expect(is(), `with ${value}`).toEqual([field, true, value])
    await pass(host, w, pauses[i % pauses.length] - TYPING)
    expect(is(), `after ${value}`).toEqual([field, true, value])
  }
}
