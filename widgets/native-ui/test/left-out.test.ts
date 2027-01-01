// What an SDK of a later catalogue than the widgets' brings is no widget's until somebody takes it in.
import { readFileSync } from 'node:fs'
import catalog from '@iii-dev/native-ui/catalog.json' with { type: 'json' }
import { expect, test } from 'vitest'
import had from '../src/had.json' with { type: 'json' }
import { propsNotHad, whyNot } from '../src/left-out.mjs'

const BAND = {
  name: 'Band',
  props: [
    { tag: 18, name: 'justify' },
    { tag: 19, name: 'glow' },
  ],
  slots: [
    { slot: 0, name: 'children' },
    { slot: 1, name: 'lid' },
  ],
  // `drop` is an event of before, and another component's.
  events: ['press', 'drop', 'spin'],
}
const NEWER = {
  events: [
    { tag: 1, name: 'press' },
    { tag: 15, name: 'drop' },
    { tag: 30, name: 'spin' },
  ],
  commonProps: [
    { tag: 9, name: 'alignSelf' },
    { tag: 10, name: 'sendsTo' },
  ],
  types: [
    BAND,
    // It had no slot at all.
    { name: 'Divider', props: [], slots: [{ slot: 0, name: 'word' }], events: [] },
    { name: 'Orbit', props: [{ tag: 16, name: 'turns' }], slots: [], events: [] },
  ],
}

test('a component or a function that nobody took in', () => {
  for (const name of ['Orbit', 'pickFiles']) expect(whyNot(name), name).toContain('after widgets did')
  for (const name of ['Band', 'parseUrl']) expect(whyNot(name), name).toBeUndefined()
  expect(whyNot('Sheet')).toContain('<Show>')
})

test('a prop, a slot or an event that a component of before got', () => {
  const later = ['Band.glow', 'Band.lid', 'Band.onDrop', 'Band.onSpin', 'Divider.word', 'sendsTo']
  expect(Object.keys(propsNotHad(NEWER)).sort()).toEqual([...later, 'Image.file'].sort())
})

test('the newest component and its event, in the SDK as it is', () => {
  expect(whyNot('FileView')).toContain('after widgets did')
  const without = Object.keys(propsNotHad(catalog))
  expect(without).not.toContain('Band.onStep')
  // As when a component of before hears it too.
  const types = catalog.types.map((type) =>
    type.name === 'Band' ? { ...type, events: [...type.events, 'step'] } : type,
  )
  expect(Object.keys(propsNotHad({ ...catalog, types })).sort()).toEqual([...without, 'Band.onStep'].sort())
})

test('what it says of a component is there', () => {
  for (const [name, { type, prop, slot, events }] of Object.entries(had.types)) {
    const its = catalog.types.find((one) => one.tag === type)
    expect(its?.name).toBe(name)
    expect(its?.props.map(({ tag }) => tag)).toContain(prop)
    if (slot !== null) expect(its?.slots.map((one) => one.slot)).toContain(slot)
    const heard: string[] = its?.events ?? []
    const numbers = catalog.events.filter((event) => heard.includes(event.name)).map(({ tag }) => tag)
    expect(numbers).toEqual(expect.arrayContaining(events))
  }
})

test('the table that the worker embeds has none of them', () => {
  const { components, left_out } = JSON.parse(readFileSync(new URL('../dist/sdk.json', import.meta.url), 'utf8'))
  for (const name of ['Mosaic', 'FileFace', 'FileView', 'filesTo', 'Band.ground'])
    expect(name in left_out, name).toBe(true)
  const has = Object.entries<{ props: object }>(components).flatMap(([name, { props }]) =>
    Object.keys(props).flatMap((prop) => [prop, `${name}.${prop}`]),
  )
  for (const name of ['Band.justify', 'Band.onPress', 'Stat.footer']) expect(has).toContain(name)
  for (const name of has) expect(name in left_out, name).toBe(false)
})
