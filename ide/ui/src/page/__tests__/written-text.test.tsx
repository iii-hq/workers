import { isValidElement, type ReactElement, type ReactNode } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { useWrittenText, WrittenTextRow } from '../WrittenText'
import type { Revision, Written } from '../written-texts'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))
vi.mock('@iii-dev/console-ui/format', () => ({ errorMessage: (error: { message: string }) => error.message }))

type Props = Record<string, unknown> & { children?: ReactNode }

function elements(node: unknown): ReactElement<Props>[] {
  if (Array.isArray(node)) return node.flatMap(elements)
  return isValidElement<Props>(node) ? [node, ...elements(node.props.children)] : []
}

let asked: (Revision | undefined)[]
let answer: { resolve(written: Written): void; reject(error: Error): void }
const focus = vi.fn()

const write = (revision?: Revision) => {
  asked.push(revision)
  return new Promise<Written>((resolve, reject) => {
    answer = { resolve, reject }
  })
}

const settled = () => new Promise((resolve) => setTimeout(resolve))

function open(initial = '', withWrite = true) {
  const field = mount(() => useWrittenText(initial, withWrite ? write : undefined) as never, {})
  const now = () => field.result as unknown as ReturnType<typeof useWrittenText>
  const buttons = () => elements(WrittenTextRow(now().row!)).filter((element) => element.type === 'button')
  return {
    ...field,
    now,
    words: () => buttons().map((element) => element.props.children),
    async press(label: string, isLeft = false) {
      const button = buttons().find((element) => element.props.children === label)!
      const ownerDocument = { activeElement: null as unknown }
      const currentTarget = { ownerDocument, form: { querySelector: () => ({ focus }) } }
      ownerDocument.activeElement = isLeft ? null : currentTarget
      ;(button.props.onClick as (event: unknown) => void)({ currentTarget })
      await settled()
    },
    async write(text: string) {
      answer.resolve({ text, model: 'small::one' })
      await settled()
    },
  }
}

beforeEach(() => {
  asked = []
  focus.mockClear()
})

describe('a text written for the person', () => {
  it('is written only when asked for, and changed on request', async () => {
    const field = open()
    expect(asked).toEqual([])
    expect(field.words()).toEqual(['Generate'])
    await field.press('Generate')
    expect(field.now().isWriting).toBe(true)
    expect(field.words()).toEqual(['Stop'])
    expect(focus).not.toHaveBeenCalled()
    await field.write('login form')
    expect(field.now().text).toBe('login form')
    // Enter takes it from there.
    expect(focus).toHaveBeenCalledTimes(1)
    expect(field.words()).toEqual(['Try again', 'Shorter'])
    await field.press('Shorter')
    expect(asked).toEqual([undefined, { previous: 'login form', change: 'shorter' }])
    await field.write('login')
    await field.press('Undo')
    expect(field.now().text).toBe('login form')
  })

  it('gives back what was typed, and the field gets the focus', async () => {
    const field = open()
    field.now().type('mine')
    await field.press('Generate', true)
    await field.write('theirs')
    expect(focus).not.toHaveBeenCalled()
    await field.press('Undo')
    expect(field.now().text).toBe('mine')
    expect(focus).toHaveBeenCalledTimes(1)
  })

  it('does not arrive after Stop or once the field starts over', async () => {
    const field = open()
    await field.press('Generate')
    await field.press('Stop')
    field.now().type('mine')
    await field.write('late')
    expect(field.now().text).toBe('mine')

    await field.press('Generate')
    field.now().reset('')
    await field.write('late')
    expect(field.now().text).toBe('')
    expect(field.now().isWriting).toBe(false)
  })

  it('says why nothing was written and leaves the text alone', async () => {
    const field = open('old/name')
    await field.press('Generate')
    answer.reject(new Error('no model'))
    await settled()
    expect(field.now().text).toBe('old/name')
    expect(field.now().row!.error).toBe('no model')
    expect(field.words()).toEqual(['Generate'])
  })

  it('names the model that wrote it, until the text is another', async () => {
    const field = open()
    const said = () => elements(WrittenTextRow(field.now().row!)).find((element) => element.props.role === 'status')!.props.children
    await field.press('Generate')
    await field.write('login form')
    expect(said()).toBe('Written by small::one')
    field.now().type('mine')
    expect(said()).not.toContain('small::one')
  })

  it('has no row where nothing can be written', () => {
    expect(open('', false).now().row).toBeNull()
  })
})
