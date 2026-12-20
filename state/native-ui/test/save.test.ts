import { describe, expect, it } from 'vitest'
import { has, isObject, type Json, put, same } from '../src/json'
import { changeCount, editsOf, type Op, planSave, readSave } from '../src/save'

/** `state::update` as the worker applies it (the ops this app sends). */
function apply(value: Json, ops: Op[]): Json {
  let out = structuredClone(value)
  for (const op of ops) {
    if (op.type === 'set' && op.path === '') out = op.value
    else if (op.type === 'merge') {
      let at = out
      for (const step of op.path) {
        if (!isObject(at)) throw new Error('not an object')
        if (!has(at, step) || !isObject(at[step])) put(at, step, {})
        at = at[step]
      }
      for (const key of Object.keys(op.value)) put(at as any, key, op.value[key])
    } else if (isObject(out)) {
      if (op.type === 'set') put(out, op.path, op.value)
      else delete out[op.path]
    }
  }
  return out
}
const write = (base: Json, mine: Json, current: Json = base) => {
  const plan = planSave(base, mine, current)
  if (plan.kind !== 'write') throw new Error(plan.kind)
  // Whatever the ops are, they make the value the plan says.
  expect(apply(current, plan.ops)).toEqual(plan.expected)
  return plan
}

const ORDER = { status: 'paid', total: 189.9, gift: false, customer: { name: 'Ana', tier: 'gold' }, items: [{ q: 1 }] }

describe('a save writes only what changed', () => {
  it.each<[string, Json, Op[]]>([
    ['a field', { ...ORDER, status: 'shipped' }, [{ type: 'set', path: 'status', value: 'shipped' }]],
    [
      'a nested field',
      { ...ORDER, customer: { ...ORDER.customer, tier: 'silver' } },
      [{ type: 'merge', path: ['customer'], value: { tier: 'silver' } }],
    ],
    ['a list, whole', { ...ORDER, items: [{ q: 2 }] }, [{ type: 'set', path: 'items', value: [{ q: 2 }] }]],
    ['a new field', { ...ORDER, note: 'x' }, [{ type: 'set', path: 'note', value: 'x' }]],
  ])('%s', (_, mine, ops) => {
    expect(write(ORDER, mine).ops).toEqual(ops)
  })

  it('a field taken away, at the top and inside', () => {
    const { gift: _, ...rest } = ORDER
    expect(write(ORDER, rest).ops).toEqual([{ type: 'remove', path: 'gift' }])
    expect(write(ORDER, { ...ORDER, customer: { name: 'Ana' } }).ops).toEqual([
      { type: 'set', path: 'customer', value: { name: 'Ana' } },
    ])
  })

  it('several at once, two of the same object in one op', () => {
    const mine = { ...ORDER, status: 'shipped', customer: { name: 'Bia', tier: 'silver' } }
    expect(write(ORDER, mine).ops).toEqual([
      { type: 'set', path: 'status', value: 'shipped' },
      { type: 'merge', path: ['customer'], value: { name: 'Bia', tier: 'silver' } },
    ])
    expect(changeCount(ORDER, mine)).toBe(3)
  })

  it('a value that is not an object, or becomes something else', () => {
    expect(write(5, 6).ops).toEqual([{ type: 'set', path: '', value: 6 }])
    expect(write({ a: 1 }, [1]).ops).toEqual([{ type: 'set', path: '', value: [1] }])
    expect(write(null, { a: 1 }).ops).toEqual([{ type: 'set', path: '', value: { a: 1 } }])
  })

  it('a key with a dot is one key', () => {
    expect(write({ 'a.b': 1 }, { 'a.b': 2 }).ops).toEqual([{ type: 'set', path: 'a.b', value: 2 }])
  })

  it.each([
    ['an empty name', ''],
    ['__proto__', '__proto__'],
    ['a name past 256 bytes', 'é'.repeat(200)],
  ])('%s has no op: the value is written whole', (_, name) => {
    const at = (n: number) => JSON.parse(JSON.stringify({ ok: 1 }).replace('}', `,${JSON.stringify(name)}:${n}}`))
    expect(write(at(1), at(2)).ops).toEqual([{ type: 'set', path: '', value: at(2) }])
  })

  it('nothing, when nothing is different', () => {
    expect(planSave(ORDER, structuredClone(ORDER), ORDER)).toEqual({ kind: 'nothing' })
    expect(planSave({ a: 1, b: 2 }, { b: 2, a: 1 }, { a: 1, b: 2 })).toEqual({ kind: 'nothing' })
  })
})

describe('someone else wrote meanwhile', () => {
  const mine = { ...ORDER, status: 'shipped' }

  it('another field: both are kept, and it says so', () => {
    const plan = write(ORDER, mine, { ...ORDER, tracking: 'BR1' })
    expect(plan.expected).toEqual({ ...ORDER, status: 'shipped', tracking: 'BR1' })
    expect(plan.kept).toEqual([['tracking']])
    const after = plan.expected
    expect(readSave(plan, { before: plan.current, after, errors: [] })).toEqual({
      kind: 'saved',
      value: after,
      line: 'Saved, and kept the new tracking',
    })
  })

  it('a neighbour inside the same object is kept too', () => {
    const nested = { ...ORDER, customer: { ...ORDER.customer, tier: 'silver' } }
    const theirs = { ...ORDER, customer: { ...ORDER.customer, name: 'Bia' } }
    expect(write(ORDER, nested, theirs).expected).toEqual({ ...ORDER, customer: { name: 'Bia', tier: 'silver' } })
  })

  it('the same field: it stops, with the three values', () => {
    expect(planSave(ORDER, mine, { ...ORDER, status: 'cancelled' })).toEqual({
      kind: 'conflict',
      conflicts: [{ path: ['status'], base: 'paid', mine: 'shipped', theirs: 'cancelled' }],
    })
  })

  it('the same field with the same value is no conflict', () => {
    expect(planSave(ORDER, mine, mine)).toEqual({ kind: 'nothing' })
  })

  it('the object it was in is gone or is something else', () => {
    const nested = { ...ORDER, customer: { ...ORDER.customer, tier: 'silver' } }
    expect(planSave(ORDER, nested, { ...ORDER, customer: null })).toEqual({
      kind: 'conflict',
      conflicts: [{ path: ['customer'], base: ORDER.customer, mine: nested.customer, theirs: null }],
    })
    expect(planSave(ORDER, nested, 5)).toMatchObject({ kind: 'conflict', conflicts: [{ path: [], theirs: 5 }] })
  })

  it('the key is gone', () => {
    expect(planSave(ORDER, mine, undefined)).toEqual({ kind: 'gone' })
  })

  it('a stored null is not a missing key', () => {
    expect(planSave(null, 1, null)).toMatchObject({ kind: 'write' })
  })
})

describe('a number JavaScript cannot hold', () => {
  const big = 2 ** 53 + 2
  it('is never written back', () => {
    expect(
      planSave({ id: big, a: { x: 1, id: big } }, { id: big, a: { id: big } }, { id: big, a: { x: 1, id: big } }).kind,
    ).toBe('refused')
  })
  it('does not stop a change beside it', () => {
    expect(write({ id: big, a: 1 }, { id: big, a: 2 }).ops).toEqual([{ type: 'set', path: 'a', value: 2 }])
  })
})

describe('the answer', () => {
  const plan = write(ORDER, { ...ORDER, status: 'shipped' })

  it('says when the write landed over a change that came in between', () => {
    const before = { ...ORDER, status: 'cancelled' }
    expect(readSave(plan, { before, after: plan.expected, errors: [] })).toMatchObject({
      kind: 'overwrote',
      conflicts: [{ path: ['status'], base: 'paid', mine: 'shipped', theirs: 'cancelled' }],
    })
  })

  it('does not call a change elsewhere an overwrite', () => {
    const before = { ...ORDER, total: 1 }
    const after = { ...before, status: 'shipped' }
    expect(readSave(plan, { before, after, errors: [] })).toEqual({ kind: 'saved', value: after, line: 'Saved' })
  })

  it('an op refused is not a save', () => {
    expect(readSave(plan, { before: ORDER, after: ORDER, errors: ['path too deep'] })).toMatchObject({
      kind: 'partly',
      line: 'Not all of it was saved: path too deep',
    })
    expect(readSave(plan, { before: ORDER, after: ORDER, errors: [] }).kind).toBe('partly')
  })
})

it('any edit of any value ends as the person left it', () => {
  // A small generator: values of four keys, three kinds and two levels.
  let seed = 7
  const next = (n: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648
    return seed % n
  }
  const value = (depth: number): Json => {
    const kind = next(depth ? 6 : 4)
    if (kind < 4) return [1, 'x', null, [1, 2]][kind] as Json
    return Object.fromEntries(['a', 'b', '', 'c.d'].filter(() => next(2)).map((k) => [k, value(depth - 1)]))
  }
  for (let i = 0; i < 2000; i++) {
    const [base, mine] = [value(3), value(3)]
    const plan = planSave(base, mine, base)
    if (same(base, mine)) expect(plan.kind).toBe('nothing')
    else {
      expect(write(base, mine).expected).toEqual(mine)
      expect(editsOf(base, mine).length).toBeGreaterThan(0)
    }
  }
})
