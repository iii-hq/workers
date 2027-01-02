import { expect, test } from 'vitest'
import { readModels, Selection } from '../src/models.ts'
import { Place } from './support.ts'

const option = (id: string, ...values: string[]) => ({ id, values: values.map((value) => ({ value })) })
const variant = (values: Record<string, string>, isDefault = false) => ({
  params: Object.entries(values).map(([id, value]) => ({ id, value })),
  isDefault,
})

test('the last choice wins, including a change that moves effort back down', async () => {
  const model = {
    id: 'auto',
    displayName: 'Auto',
    parameters: [option('effort', 'low', 'high', 'xhigh', 'max'), option('thinking', 'off', 'on')],
    variants: [
      variant({ effort: 'low', thinking: 'off' }),
      variant({ effort: 'high', thinking: 'off' }),
      variant({ effort: 'high', thinking: 'on' }),
      variant({ effort: 'xhigh', thinking: 'on' }),
      variant({ effort: 'max', thinking: 'on' }),
    ],
  }
  const place = new Place(`export const models = () => [${JSON.stringify(model)}]; export const turn = () => {}`)
  const running = place.start()
  const sessionId = await running.ready()
  const set = async (configId: string, value: string) => {
    const { result } = await running.ask('session/set_config_option', { sessionId, configId, value })
    return result.configOptions.map((item: { currentValue: string }) => item.currentValue)
  }
  expect(await set('effort', 'max')).toEqual(['auto', 'max', 'on'])
  expect(await set('thinking', 'off')).toEqual(['auto', 'high', 'off'])
  await running.prompt(sessionId)
  expect(place.calls('send')[0]!.send.model.params).toEqual(variant({ effort: 'high', thinking: 'off' }).params)
})

test('Fast starts off even when that changes the default, and an equal distance goes to the earlier choice', () => {
  const selection = new Selection()
  selection.learn(
    readModels([
      {
        id: 'auto',
        displayName: 'Auto',
        parameters: [option('context', 'small', 'medium', 'large'), option('fast', 'true', 'false')],
        variants: [
          variant({ context: 'large', fast: 'false' }),
          variant({ context: 'medium', fast: 'true' }, true),
          variant({ context: 'small', fast: 'false' }),
        ],
      },
    ]),
  )
  expect(selection.sent.params).toEqual(variant({ context: 'small', fast: 'false' }).params)
  selection.set('fast', 'on')
  expect(selection.sent.params).toEqual(variant({ context: 'medium', fast: 'true' }).params)
  selection.set('fast', 'off')
  expect(selection.sent.params).toEqual(variant({ context: 'small', fast: 'false' }).params)
})

test('a missing parameter or choice does not constrain that option', () => {
  const selection = new Selection()
  selection.learn(
    readModels([
      {
        id: 'auto',
        displayName: 'Auto',
        parameters: [option('effort', 'low', 'high'), option('context', 'a', 'b'), option('thinking', 'off', 'on')],
        variants: [
          variant({ effort: 'low', context: 'a', thinking: 'off' }),
          variant({ effort: 'high', context: 'a' }),
          variant({ effort: 'high', context: 'a', thinking: 'on' }),
        ],
      },
    ]),
  )
  selection.set('context', 'b')
  selection.set('thinking', 'on')
  expect(selection.sent.params).toEqual(variant({ effort: 'low', context: 'b', thinking: 'on' }).params)
})
