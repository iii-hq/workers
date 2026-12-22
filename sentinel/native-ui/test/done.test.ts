/** What the worker answers when there was nothing left to do is not a thing done here. */
import { describe, expect, it } from 'vitest'
import { look, NOW } from './data'
import { called, changed, read, world } from './fake'
import { home, on, shown } from './kit'

/** Somebody else does it on another screen, and this one was not told yet. */
const meanwhile = (w: ReturnType<typeof world>, id: string, more: object) => Object.assign(w.groups[id].row, more)

describe('a decision that was taken already', () => {
  it('to silence is not said to be this one, and has no way back here', async () => {
    const w = world()
    const host = await on('root', {}, w)
    await host.press('silence:grp_smtp')
    meanwhile(w, 'smtp', { status: 'ignored', ignore_rule: { kind: 'forever' } })
    await host.press('silence-forever')
    expect(host.toasts.at(-1)?.text).toBe('It was silenced like that already')
    expect(shown(host, 'done:grp_smtp')).toBe(false)
    await changed(host, 'smtp')
    expect(shown(host, 'done:grp_smtp')).toBe(false)
  })

  it('to close counts only what this one closed', async () => {
    const w = world()
    const host = await on('root', {}, w)
    meanwhile(w, 'stock', { status: 'resolved', resolved_at_ms: NOW })
    await host.press('solved:grp_wh')
    await changed(host, 'wh')
    expect(read(host, 'done:grp_wh')).toContain('Closed, with the one that came with it')
    // Its undo leaves the other person's alone.
    await host.press('undo:grp_wh')
    expect(called(host, 'sentinel::groups::undo').map((c) => c.group_id)).toEqual(['grp_wh', 'grp_gave'])
  })

  it('to close all of them says so, and offers nothing to take back', async () => {
    const w = world()
    const host = await on('root', {}, w)
    for (const id of ['wh', 'stock', 'gave']) meanwhile(w, id, { status: 'resolved', resolved_at_ms: NOW })
    await host.press('solved:grp_wh')
    expect(host.toasts.at(-1)?.text).toBe('It was closed already')
    await changed(host, 'wh')
    expect(shown(host, 'done:grp_wh')).toBe(false)
  })

  it('that is not possible any more says why, and shows what is there', async () => {
    const w = world()
    const host = await on('root', {}, w)
    w.looks.unshift(look('smtp', { status: 'running', created_ms: NOW, finished_ms: undefined }))
    meanwhile(w, 'smtp', { status: 'investigating' })
    await host.press('silence:grp_smtp')
    await host.press('silence-some')
    expect(host.toasts.at(-1)?.text).toBe('Couldn’t silence it: something else happened to it meanwhile')
    expect(shown(host, 'looking:grp_smtp')).toBe(true)
  })

  it('to hear one again that is heard already is not one of this screen', async () => {
    const w = world()
    const host = await on('quiet', {}, w)
    await host.press('silent:grp_addr')
    meanwhile(w, 'addr', { status: 'new', ignore_rule: undefined })
    await host.press('hear:grp_addr')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
    expect(shown(host, 'silent:grp_addr')).toBe(false)
  })
})

describe('an agent', () => {
  const working = () => {
    const w = world()
    w.groups.smtp.row.status = 'investigating'
    w.looks.unshift(look('smtp', { status: 'running', created_ms: NOW - 38_000, finished_ms: undefined }))
    return w
  }

  it('that ended before it was stopped was not stopped', async () => {
    for (const from of ['page', 'widget']) {
      const w = working()
      const host =
        from === 'page'
          ? await on('problem', { id: 'grp_smtp' }, w)
          : await home('step', 'M', {}, w, { ui: { confirm: () => true } })
      if (from === 'widget' && !read(host, 'step').includes('SMTP 421 too many connections'))
        await host.press('step-next')
      Object.assign(w.looks[0], { status: 'completed', finished_ms: NOW, duration_ms: 38_000 })
      w.groups.smtp.row.status = 'new'
      await host.press(from === 'page' ? 'stop' : 'step-go')
      expect(host.toasts.at(-1)?.text, from).toBe('It had ended already')
      expect(read(host).join('\n'), from).not.toContain('You stopped it')
    }
  })

  it('that was looking already did not get what is written now', async () => {
    const w = world()
    const host = await on('problem', { id: 'grp_reset' }, w)
    await host.press('look-again')
    await host.type('again-hint', 'the disk was full')
    w.looks.unshift(look('reset', { id: 'inv_other', status: 'running', created_ms: NOW, finished_ms: undefined }))
    w.groups.reset.row.status = 'investigating'
    await host.press('again-act')
    expect(host.toasts.at(-1)?.text).toBe('An agent was looking into it already, and did not get what you wrote')
    expect(w.looks.filter((l) => l.status === 'running')).toHaveLength(1)
  })
})
