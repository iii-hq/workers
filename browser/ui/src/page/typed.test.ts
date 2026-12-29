import { describe, expect, it } from 'vitest'
import { inTypedOrder, typedByComposition, typedByInput } from './typed'

const Backspace = { key: 'Backspace' }

describe('what an edit of the hidden field sends to the page', () => {
  it('sends the character a key wrote, whatever was held for it', () => {
    expect(typedByInput('insertText', '@')).toEqual([{ text: '@' }])
  })

  it('sends a phone’s Backspace and Enter as keys', () => {
    expect(typedByInput('deleteContentBackward', null)).toEqual([Backspace])
    expect(typedByInput('insertLineBreak', null)).toEqual([{ key: 'Enter' }])
    expect(typedByInput('insertText', 'one\ntwo')).toEqual([{ text: 'one' }, { key: 'Enter' }, { text: 'two' }])
  })

  it.each(['historyUndo', 'historyRedo', 'deleteWordBackward', 'deleteSoftLineBackward', 'deleteByCut'])(
    'keeps %s of the field itself from the page',
    (edit) => expect(typedByInput(edit, null)).toEqual([]),
  )

  it('sends only what changed in a composed word', () => {
    expect(typedByComposition('', 'h')).toEqual([{ text: 'h' }])
    expect(typedByComposition('hel', 'hell')).toEqual([{ text: 'l' }])
    expect(typedByComposition('helo', 'hello')).toEqual([Backspace, { text: 'lo' }])
    expect(typedByComposition('^', '')).toEqual([Backspace])
    expect(typedByComposition('né', 'né')).toEqual([])
    expect(typedByComposition('a👍', 'a')).toEqual([Backspace])
  })
})

describe('the order in which it goes out', () => {
  it('holds text back for the keys before it, and a key only for text', async () => {
    const began: string[] = []
    const done = new Map<string, () => void>()
    const order = inTypedOrder((send) => send())
    const send = (name: string) => () => {
      began.push(name)
      return new Promise<void>((resolve) => done.set(name, resolve))
    }
    const settle = () => new Promise((resolve) => setTimeout(resolve))
    order.text(send('helo'))
    order.key(send('Backspace 1'))
    order.key(send('Backspace 2'))
    order.text(send('lo'))
    await settle()
    expect(began).toEqual(['helo'])
    done.get('helo')?.()
    await settle()
    expect(began).toEqual(['helo', 'Backspace 1', 'Backspace 2'])
    done.get('Backspace 2')?.()
    await settle()
    expect(began).toHaveLength(3)
    done.get('Backspace 1')?.()
    await settle()
    expect(began.at(-1)).toBe('lo')
  })
})
