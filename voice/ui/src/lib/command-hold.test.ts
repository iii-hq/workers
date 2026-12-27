import { describe, expect, it } from 'vitest'
import { createCommandHold } from './command-hold'

/** A keyboard: what is down goes along with each press, as the browser tells it. */
function rig() {
  let time = 0
  const hold = createCommandHold(() => time)
  const held = new Set<string>()
  const flags = () => ({ altKey: held.has('AltLeft'), ctrlKey: held.has('ControlLeft'), metaKey: held.has('MetaLeft'), shiftKey: held.has('ShiftLeft') })
  const down = (...codes: string[]) => {
    for (const code of codes) {
      held.add(code)
      hold.keydown({ code, key: code.replace(/^Key|Left$/g, ''), ...flags() })
    }
  }
  const up = (...codes: string[]) => codes.map((code) => {
    held.delete(code)
    return hold.keyup({ code })
  })
  /** Let go without a word to the page. */
  const lost = (...codes: string[]) => { for (const code of codes) held.delete(code) }
  return { hold, down, up, lost, wait: (ms: number) => { time += ms } }
}
const CHORD = ['AltLeft', 'ShiftLeft', 'KeyD']

describe('the Dictate shortcut', () => {
  it('finishes when it is let go after a while, once', () => {
    const { hold, down, up, wait } = rig()
    down(...CHORD); hold.started(); wait(600)
    expect(up('KeyD', 'ShiftLeft', 'AltLeft')).toEqual([true, false, false])
  })
  it('leaves a tapped one listening, whatever is typed then', () => {
    const { hold, down, up, wait } = rig()
    down(...CHORD); hold.started(); wait(100)
    expect(up('KeyD', 'ShiftLeft', 'AltLeft')).toEqual([false, false, false])
    wait(5_000)
    down('ShiftLeft', 'KeyA')
    expect(up('KeyA', 'ShiftLeft')).toEqual([false, false])
  })
  it('has nothing to do with keys pressed after a start without any', () => {
    const { hold, down, up, wait } = rig()
    hold.started(); wait(5_000)
    down('ControlLeft')
    expect(up('ControlLeft')).toEqual([false])
  })
  it('forgets a chord whose release went to another window', () => {
    const { hold, down, up, wait } = rig()
    down(...CHORD); hold.started(); wait(600); hold.reset()
    expect(up('ShiftLeft')).toEqual([false])
  })
  it('knows a key by its place when its name changes, and forgets one whose release never came', () => {
    const { hold, down, up, lost, wait } = rig()
    // Alt is called Meta while Shift is down, and only its place tells that it is the same.
    down('AltLeft', 'ShiftLeft'); up('ShiftLeft', 'AltLeft')
    down('MetaLeft', 'KeyD'); lost('KeyD'); up('MetaLeft')
    down('KeyX')
    hold.started(); wait(5_000)
    down('ShiftLeft')
    expect(up('ShiftLeft')).toEqual([false])
  })
})
