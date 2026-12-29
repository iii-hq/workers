import { describe, expect, it } from 'vitest'
import { type AppServers, aboutRow, appsRow, askedAbout, choiceOf, waitsForAYes, whyNot } from '../src/apps-setting'

const known: AppServers = {
  all: 'show',
  servers: [
    { server: 'garden', namespace: 'laptop', changed: false },
    { server: 'garden', namespace: 'default', choice: 'dont_show', changed: true, identity: 'two' },
    { server: 'shed', namespace: 'laptop', changed: false },
  ],
}

describe('whose apps show', () => {
  it('is the row of the server on this page', () => {
    expect(appsRow(known, 'garden')?.namespace).toBe('default')
    // Another machine's server of that name is not the one on this page.
    expect(appsRow(known, 'shed')).toBeUndefined()
    expect(appsRow(known, 'pond')).toBeUndefined()
  })

  it('changes one server, or all of them, and nothing else', () => {
    const of = { server: 'garden', namespace: 'default' }
    const shown = choiceOf(known, 'show', of)
    expect(shown.servers[1]).toEqual({ ...of, choice: 'show', changed: false, identity: 'two' })
    expect([shown.all, shown.servers[0], shown.servers[2]]).toEqual(['show', known.servers[0], known.servers[2]])

    // Neither "don't show" nor taking a choice back is a yes to a changed server.
    expect(choiceOf(known, 'dont_show', of).servers[1].changed).toBe(true)
    expect(choiceOf(known, null, of).servers[1]).toEqual({ ...of, changed: true, identity: 'two' })

    const none = choiceOf(known, 'dont_show', {})
    expect(none).toEqual({ ...known, all: 'dont_show' })
  })

  it('asks about a changed server only where its apps would show', () => {
    const waits = (all: 'show' | 'dont_show', choice?: 'show' | 'dont_show', changed = true) =>
      waitsForAYes({ ...known, all }, { server: 'garden', namespace: 'default', choice, changed })
    expect([waits('show'), waits('show', 'show'), waits('dont_show', 'show')]).toEqual([true, true, true])
    expect([waits('dont_show'), waits('show', 'dont_show'), waits('show', 'show', false)]).toEqual([
      false,
      false,
      false,
    ])
  })

  it('keeps to the changed server it asked about', () => {
    const [, changed] = known.servers
    const third = { ...changed, identity: 'three' }
    expect(askedAbout(undefined, changed)).toBe('two')
    expect(askedAbout('two', third)).toBe('two')
    expect(askedAbout('two', { ...third, changed: false })).toBeUndefined()
    expect(askedAbout('two', undefined)).toBeUndefined()
  })

  it('says when nobody knows which server it is', () => {
    const [unknown, changed] = known.servers
    expect(aboutRow(known, unknown)).toMatch(/^Nobody can say/)
    expect(aboutRow(known, changed)).toMatch(/^Another server/)
    expect(aboutRow(known, { ...unknown, identity: 'one' })).toMatch(/^Some tools/)
  })

  it('says in words why a choice was not saved', () => {
    const refused = (code: string) =>
      whyNot({ code: 'invocation_failed', message: `handler error: {"code":"${code}","message":"no"}` })
    expect(refused('changed_again')).toMatch(/^Another server/)
    expect(refused('unread')).toMatch(/^Nobody can say/)
    expect(whyNot('timed out')).toBe('timed out')
  })
})
