import { expect, test } from 'vitest'
import { Place } from './support.ts'

/** Two models with different parameters, as Cursor's documentation shows them, and one with none. */
const LIST = [
  {
    id: 'big-1',
    displayName: 'Big 1',
    description: 'Thinks long',
    parameters: [
      { id: 'context', displayName: 'Context', values: [{ value: '1m', displayName: '1M' }, { value: '200k' }] },
      { id: 'reasoning', displayName: 'Reasoning', values: [{ value: 'low' }, { value: 'high', displayName: 'High' }] },
      { id: 'fast', displayName: 'Fast', values: [{ value: 'true', displayName: 'Fast' }, { value: 'false' }] },
    ],
    variants: [
      { displayName: 'Big 1 Fast', params: [{ id: 'fast', value: 'true' }] },
      {
        displayName: 'Big 1',
        isDefault: true,
        params: [
          { id: 'context', value: '200k' },
          { id: 'reasoning', value: 'high' },
          { id: 'fast', value: 'true' },
        ],
      },
    ],
  },
  {
    id: 'router',
    displayName: 'Router',
    parameters: [{ id: 'optimize_for', values: [{ value: 'cost' }, { value: 'balanced' }] }],
  },
  { id: 'auto', displayName: 'Auto' },
]
const withList = (list: unknown, turn = '() => {}') =>
  new Place(`export const models = () => (${JSON.stringify(list)}); export const turn = ${turn}`)

const MODELS = [
  { value: 'big-1', name: 'Big 1', description: 'Thinks long' },
  { value: 'router', name: 'Router' },
  { value: 'auto', name: 'Auto' },
]
const modelOption = (currentValue: string) => ({
  id: 'model',
  name: 'Model',
  category: 'model',
  type: 'select',
  currentValue,
  options: MODELS,
})
const big = (context: string, reasoning: string, fast: string) => [
  modelOption('big-1'),
  {
    id: 'context',
    name: 'Context',
    category: 'model_config',
    type: 'select',
    currentValue: context,
    options: [
      { value: '1m', name: '1M' },
      { value: '200k', name: '200k' },
    ],
  },
  {
    id: 'reasoning',
    name: 'Reasoning',
    category: 'thought_level',
    type: 'select',
    currentValue: reasoning,
    options: [
      { value: 'low', name: 'low' },
      { value: 'high', name: 'High' },
    ],
  },
  {
    id: 'fast',
    name: 'Fast',
    category: 'speed',
    type: 'select',
    currentValue: fast,
    options: [
      { value: 'off', name: 'Off' },
      { value: 'on', name: 'On' },
    ],
  },
]

test('the options follow the model, and every parameter goes with every message', async () => {
  const place = withList(LIST)
  const running = place.start()
  await running.signIn()
  const { sessionId, configOptions } = (await running.open()).result
  expect(configOptions).toEqual([modelOption('auto')])
  const set = async (configId: string, value: unknown) =>
    (await running.ask('session/set_config_option', { sessionId, configId, value })).result.configOptions

  await running.prompt(sessionId)
  // Fast is off although Cursor's usual choice has it on.
  expect(await set('model', 'big-1')).toEqual(big('200k', 'high', 'off'))
  await running.prompt(sessionId)
  await running.prompt(sessionId)
  await set('fast', 'on')
  expect(await set('reasoning', 'low')).toEqual(big('200k', 'low', 'on'))
  // The model it is in already changes nothing.
  expect(await set('model', 'big-1')).toEqual(big('200k', 'low', 'on'))
  await running.prompt(sessionId)
  const router = await set('model', 'router')
  expect(router.slice(1)).toEqual([
    {
      id: 'optimize_for',
      name: 'optimize_for',
      category: 'model_config',
      type: 'select',
      currentValue: 'cost',
      options: [
        { value: 'cost', name: 'cost' },
        { value: 'balanced', name: 'balanced' },
      ],
    },
  ])
  await running.prompt(sessionId)
  // Back in the first one nothing dear is left on.
  expect(await set('model', 'big-1')).toEqual(big('200k', 'high', 'off'))

  const bigParams = (reasoning: string, fast: string) => [
    { id: 'context', value: '200k' },
    { id: 'reasoning', value: reasoning },
    { id: 'fast', value: fast },
  ]
  expect(place.calls('send').map(({ send }) => send.model)).toEqual([
    { id: 'auto' },
    { id: 'big-1', params: bigParams('high', 'false') },
    { id: 'big-1', params: bigParams('high', 'false') },
    { id: 'big-1', params: bigParams('low', 'true') },
    { id: 'router', params: [{ id: 'optimize_for', value: 'cost' }] },
  ])
})

test('what is not offered is refused with the choices, and changes nothing', async () => {
  const place = withList(LIST)
  const running = place.start()
  const sessionId = await running.ready()
  const set = (configId: string, value: unknown, more = {}) =>
    running.ask('session/set_config_option', { sessionId, configId, value, ...more })
  const says = async (configId: string, value: unknown, message: string, more = {}) =>
    expect((await set(configId, value, more)).error).toEqual({ code: -32602, message })

  await says('model', 'small', 'Grok Build (Cursor) has no model "small". It offers: big-1, router, auto.')
  await says('reasoning', 'low', 'Grok Build (Cursor) has no option "reasoning" for this model.')
  await set('model', 'big-1')
  await says('reasoning', 'max', 'Grok Build (Cursor) has no Reasoning "max". It offers: low, high.')
  await says('fast', true, 'Grok Build (Cursor) has no Fast "true". It offers: off, on.', { type: 'boolean' })
  expect((await set('context', '1m')).result.configOptions).toEqual(big('1m', 'high', 'off'))
  const elsewhere = { sessionId: 'agent-9', configId: 'model', value: 'auto' }
  expect((await running.ask('session/set_config_option', elsewhere)).error.code).toBe(-32002)
})

test.each([
  ['its own name', LIST, 'auto'],
  ['another name', [LIST[1], { id: 'default-1', displayName: 'Default', aliases: ['auto'] }], 'default-1'],
  ['no name, beside Cursor’s router', [LIST[1], { id: 'auto-smart', displayName: 'Router' }], 'auto'],
  ['no name at all', [LIST[1], LIST[0]], 'auto'],
])('a chat starts on auto, whatever the list calls it: %s', async (_, list, start) => {
  const place = withList(list)
  const running = place.start()
  await running.signIn()
  const { sessionId, configOptions } = (await running.open()).result
  expect(configOptions[0].currentValue).toBe(start)
  expect(configOptions[0].options.map((option: { value: string }) => option.value)).toContain(start)
  await running.prompt(sessionId)
  expect(place.calls('send')[0]!.send.model).toEqual({ id: start })
})

test('a resumed chat starts anew, and the list is asked once in a process', async () => {
  const place = withList(LIST)
  const first = place.start()
  const sessionId = await first.ready()
  await first.ask('session/set_config_option', { sessionId, configId: 'model', value: 'big-1' })
  await first.open()
  expect(place.calls('models')).toHaveLength(1)
  first.child.stdin!.end()
  await first.exit
  const second = place.start()
  await second.signIn()
  expect((await second.resume(sessionId)).result).toEqual({ configOptions: [modelOption('auto')] })
  expect(place.calls('resume')[0]!.options.model).toEqual({ id: 'auto' })
})

test.each([
  ['fails', "() => { throw new errors.NetworkError('Service unavailable ' + apiKey) }"],
  ['is empty', '() => []'],
  ['has another shape', "() => [{ id: 'x', parameters: 7 }]"],
])('a list that %s leaves the chat on auto, without a word', async (_, list) => {
  const place = new Place(`
    export const models = ({ errors, apiKey }) => (${list})()
    export const turn = () => {}`)
  const running = place.start()
  await running.signIn()
  const { result } = await running.open()
  expect(result).toEqual({ sessionId: 'agent-1' })
  expect((await running.prompt('agent-1')).result).toEqual({ stopReason: 'end_turn' })
  expect(place.calls('send')[0]!.send.model).toEqual({ id: 'auto' })
  expect(running.updates()).toEqual([])
})

test.each([
  ['by its class', "new errors.AuthenticationError('Invalid API key')"],
  ['by its status', "new errors.NetworkError('Invalid API key', { status: 401 })"],
])('a key Cursor refuses for the list asks for a sign-in, new or resumed: %s', async (_, refusal) => {
  const place = new Place(`export const models = ({ errors }) => { throw ${refusal} }`)
  const running = place.start()
  await running.signIn()
  const error = { code: -32000, message: 'Invalid API key' }
  expect((await running.open()).error).toEqual(error)
  expect((await running.resume('agent-1')).error).toEqual(error)
  expect((await running.open({ _meta: { iii: { probe: true } } })).error).toEqual(error)
  expect(place.calls().map(({ call }) => call)).toEqual(['models'])
})

test('a key refused after the wait leaves the chat open', async () => {
  const place = new Place(`
    export const models = ({ errors }) => new Promise((_, no) =>
      setTimeout(() => { console.log('refused'); no(new errors.AuthenticationError('Invalid API key')) }, 4300))
    export const turn = () => {}`)
  const running = place.start()
  await running.signIn()
  expect((await running.open()).result).toEqual({ sessionId: 'agent-1' })
  await running.until(() => running.stderr.includes('refused'))
  expect((await running.prompt('agent-1')).result).toEqual({ stopReason: 'end_turn' })
  expect(running.updates()).toEqual([])
}, 10_000)

test('a slow list holds a new chat up for 4 s, and is told once it is there', async () => {
  const place = new Place(`
    export const models = () => new Promise((done) => setTimeout(done, 4600, ${JSON.stringify(LIST)}))
    export const turn = () => {}`)
  const running = place.start()
  await running.signIn()
  const start = Date.now()
  expect((await running.open()).result).toEqual({ sessionId: 'agent-1' })
  expect(Date.now() - start).toBeGreaterThan(3900)
  expect(Date.now() - start).toBeLessThan(4500)
  await running.until(() => running.updates().length > 0)
  const update = { sessionUpdate: 'config_option_update', configOptions: [modelOption('auto')] }
  expect(running.updates()).toEqual([update])
}, 10_000)
