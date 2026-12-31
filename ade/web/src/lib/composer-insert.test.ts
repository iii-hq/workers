import { describe, expect, it } from 'vitest'
import {
  attachToChat,
  type ComposerInsert,
  claimHeldFiles,
  composerTarget,
  insertIntoComposer,
  markComposerUsed,
  mountedComposerCount,
  onComposerAttach,
  onComposerFocusRequest,
  onComposerInsert,
  registerComposer,
  requestComposerFocus,
} from './composer-insert'

describe('composer inserts', () => {
  it('carries a send request alongside the text', () => {
    const seen: ComposerInsert[] = []
    const off = onComposerInsert((insert) => seen.push(insert))
    insertIntoComposer('say hi', { submit: true })
    insertIntoComposer('a draft')
    off()
    expect(seen).toEqual([
      { text: 'say hi', inline: false, submit: true },
      { text: 'a draft', inline: false, submit: false },
    ])
  })

  it('buffers a send request made before a composer is listening, for every listener that mounts', async () => {
    insertIntoComposer('queued', { submit: true })
    const shell: ComposerInsert[] = []
    const composer: ComposerInsert[] = []
    const offShell = onComposerInsert((insert) => shell.push(insert))
    const offComposer = onComposerInsert((insert) => composer.push(insert))
    expect(shell).toEqual([])
    await Promise.resolve()
    offShell()
    offComposer()
    expect(shell).toEqual([{ text: 'queued', inline: false, submit: true }])
    expect(composer).toEqual(shell)
  })
})

describe('several chats open', () => {
  it('hands an insert to one composer, never to all of them', () => {
    const offA = registerComposer('left')
    const offB = registerComposer('right')
    const seen: string[] = []
    const offInsertA = onComposerInsert(
      (i) => seen.push(`left:${i.text}`),
      'left',
    )
    const offInsertB = onComposerInsert(
      (i) => seen.push(`right:${i.text}`),
      'right',
    )

    expect(mountedComposerCount()).toBe(2)
    // Neither used yet: the first mounted.
    insertIntoComposer('one')
    // The one the person typed in last.
    markComposerUsed('right')
    insertIntoComposer('two')
    markComposerUsed('left')
    insertIntoComposer('three')

    expect(seen).toEqual(['left:one', 'right:two', 'left:three'])
    offInsertA()
    offInsertB()
    offA()
    offB()
    expect(mountedComposerCount()).toBe(0)
  })

  it('focuses the composer asked for, or the one an insert would reach', () => {
    const offA = registerComposer('left')
    const offB = registerComposer('right')
    const focused: string[] = []
    const offFocusA = onComposerFocusRequest(() => focused.push('left'), 'left')
    const offFocusB = onComposerFocusRequest(
      () => focused.push('right'),
      'right',
    )

    requestComposerFocus('right')
    markComposerUsed('left')
    requestComposerFocus()
    // `requestAnimationFrame` hands it a timestamp, not an id.
    requestComposerFocus(16.7)

    expect(focused).toEqual(['right', 'left', 'left'])
    offFocusA()
    offFocusB()
    offA()
    offB()
  })

  it('forgets a composer once it unmounts', () => {
    const off = registerComposer('gone')
    markComposerUsed('gone')
    off()
    expect(composerTarget()).toBeNull()
    markComposerUsed('gone')
    expect(mountedComposerCount()).toBe(0)
  })
})

describe('files for one chat', () => {
  const file = (name: string) => new File([], name)

  it('wait for that chat’s composer, and are claimed once', () => {
    const other: File[][] = []
    const offOther = registerComposer('other', 'chat-2')
    const off = onComposerAttach((files) => other.push(files), 'other')
    const [a, b] = [file('a'), file('b')]
    expect(attachToChat('chat-1', [a])).toBe(false)
    attachToChat('chat-1', [b])
    off()
    offOther()
    expect(other).toEqual([])
    expect(claimHeldFiles('chat-2')).toEqual([])
    expect(claimHeldFiles('chat-1')).toEqual([a, b])
    expect(claimHeldFiles('chat-1')).toEqual([])
  })

  it('go straight to its composer when the chat is open', () => {
    const seen: File[][] = []
    const offComposer = registerComposer('open', 'chat-1')
    const off = onComposerAttach((files) => seen.push(files), 'open')
    const a = file('a')
    expect(attachToChat('chat-1', [a])).toBe(true)
    off()
    offComposer()
    expect(seen).toEqual([[a]])
    expect(claimHeldFiles('chat-1')).toEqual([])
  })

  it('go to the composer somebody sees, and wait where nobody does', () => {
    const seen: string[] = []
    let behind = false
    const offs = ['front', 'behind'].flatMap((id) => [
      registerComposer(id, 'chat-1', () => id === 'behind' || behind),
      onComposerAttach(() => seen.push(id), id),
    ])
    // The one behind another tab was used last, and still does not count.
    markComposerUsed('behind')
    expect(attachToChat('chat-1', [file('a')])).toBe(true)
    expect(seen).toEqual(['front'])
    behind = true
    const b = file('b')
    expect(attachToChat('chat-1', [b])).toBe(false)
    expect(seen).toEqual(['front'])
    expect(claimHeldFiles('chat-1')).toEqual([b])
    for (const off of offs) off()
  })
})
