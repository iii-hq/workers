import type { InputProps, JsonValue, SettingsFieldProps } from '@iii-dev/console-ui'
import { isValidElement } from 'react'
import { expect, it, vi } from 'vitest'
import { DictionaryWorker, type InvalidWorker } from './DictionaryWorker'

vi.mock('@iii-dev/console-ui', () => ({ Input: 'input', SettingsField: 'label' }))

it('only shows the invalid worker and warning on the draft that produced them', () => {
  const saved = { dictionary: { worker: 'words' }, max_sessions: 4 }
  let value: JsonValue = saved
  let invalid: InvalidWorker | null = null
  function render() {
    const field = DictionaryWorker({
      value, invalid,
      onChange: (next) => { value = next },
      onInvalid: (next) => { invalid = next },
    })
    const props: SettingsFieldProps = field.props
    const input = props.renderControl({ id: 'worker' })
    if (!isValidElement<InputProps>(input)) throw new Error('missing dictionary input')
    return { input: input.props, error: props.error }
  }

  render().input.onChange?.('two words')
  expect(value).toEqual({ max_sessions: 4 })
  expect(render().input.value).toBe('two words')
  expect(render().error).toBeTruthy()

  // Reset replaces the draft without remounting the form.
  value = saved
  expect(render().input.value).toBe('words')
  expect(render().error).toBeFalsy()

  render().input.onChange?.('bad::worker')
  value = { max_sessions: 4 } // A successful save re-seeds the disabled value.
  expect(render().input.value).toBe('')
  expect(render().error).toBeFalsy()

  render().input.onChange?.('two words')
  value = { ...saved, dictionary: { worker: 'elsewhere' } }
  expect(render().input.value).toBe('elsewhere')
  expect(render().error).toBeFalsy()
  render().input.onChange?.('  trusted  ')
  expect(value).toEqual({ ...saved, dictionary: { worker: 'trusted' } })
})
