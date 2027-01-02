// @vitest-environment jsdom

import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { Input as ConsoleInput } from '@/components/ui/Input'
import { Input } from './input'

/** What a phone's keyboard reads from the field. */
function keyboard(markup: string) {
  const field = new DOMParser()
    .parseFromString(markup, 'text/html')
    .querySelector('input')
  return [
    field?.getAttribute('autocapitalize'),
    field?.getAttribute('autocorrect'),
  ]
}

describe("a phone's keyboard in a one-line field", () => {
  it('leaves the text as typed', () => {
    expect(keyboard(renderToStaticMarkup(<Input />))).toEqual(['none', 'off'])
  })

  it('leaves it in the input worker pages get, too', () => {
    const field = <ConsoleInput value="" onChange={() => {}} />
    expect(keyboard(renderToStaticMarkup(field))).toEqual(['none', 'off'])
  })

  it('writes sentences where the field asks for them', () => {
    const field = <Input autoCapitalize="sentences" autoCorrect="on" />
    expect(keyboard(renderToStaticMarkup(field))).toEqual(['sentences', 'on'])
  })
})
