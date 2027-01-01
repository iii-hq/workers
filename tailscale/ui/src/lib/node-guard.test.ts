import { describe, expect, it } from 'vitest'
import { guardReason, portHint, prefsActions, refuses, refusesPort } from './node-guard'

const nothing = { ports: [], allow: [] }

describe('the node guard on the page', () => {
  it.each([undefined, null])('refuses nothing when there is none or it is not known (%s)', (guard) => {
    expect(refuses(guard, 'logout')).toBe(false)
    expect(refusesPort(guard, 443)).toBe(false)
    expect(portHint(guard)).toBeUndefined()
  })

  it('refuses what it does not name', () => {
    const guard = { ports: [8443], allow: ['down', 'prefs'] }
    expect(refuses(guard, 'down')).toBe(false)
    expect(refuses(guard, 'login')).toBe(true)
    expect(refusesPort(guard, 8443)).toBe(false)
    expect(refusesPort(guard, 443)).toBe(true)
    expect(portHint(guard)).toBe('This worker may use 8443.')
    expect(refuses(nothing, 'down')).toBe(true)
  })

  it('refuses a change that needs two names when one is missing', () => {
    expect(refuses({ ports: [], allow: ['prefs'] }, 'prefs', 'shields')).toBe(true)
    expect(refuses({ ports: [], allow: ['shields'] }, 'prefs', 'shields')).toBe(true)
    expect(refuses({ ports: [], allow: ['prefs', 'shields'] }, 'prefs', 'shields')).toBe(false)
  })

  it.each([
    [{ ssh: true }, ['prefs']],
    [{ shields_up: false }, ['prefs', 'shields']],
    [{ advertise_exit_node: false }, ['prefs', 'exit-node']],
    [{ exit_node_allow_lan_access: true }, ['prefs', 'exit-node']],
    [{ auto_update: true }, ['prefs', 'update']],
    [{ auto_update: false }, ['prefs']],
    [{ hostname: 'box', advertise_routes: ['10.0.0.0/8'] }, ['prefs']],
    [{ hostname: 'box', advertise_routes: ['10.0.0.0/8', '::/0'] }, ['prefs', 'exit-node']],
  ])('knows what the preferences %j need', (patch, needs) => expect(prefsActions(patch)).toEqual(needs))

  it('says what is wrong with a guard in place of the usual reason', () => {
    expect(guardReason(nothing)).toContain('node_guard setting does not allow it')
    const broken = { ...nothing, problem: 'entry 1 of `allow` is not a known action' }
    expect(guardReason(broken)).toBe(
      "The node guard has a mistake: entry 1 of `allow` is not a known action. Whoever runs this machine can correct it in the worker's settings.",
    )
    expect(guardReason(broken, true)).toContain('settings and restart the worker.')
  })
})
