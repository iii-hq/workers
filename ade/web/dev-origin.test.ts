import { describe, expect, it } from 'vitest'
import { directPageOrNoOrigin } from './dev-origin'

describe('directPageOrNoOrigin', () => {
  it('passes upgrades without Origin and direct pages of the dev server', () => {
    for (const [origin, host] of [
      [undefined, undefined],
      ['http://localhost:5173', 'localhost:5173'],
      ['http://127.0.0.1:5173', '127.0.0.1:5173'],
      ['http://[::1]:5173', '[::1]:5173'],
      ['http://192.168.1.9:5173', '192.168.1.9:5173'],
      ['http://ade.localhost:5173', 'ade.localhost:5173'],
      ['http://localhost', 'localhost:80'],
    ] as const) {
      expect(directPageOrNoOrigin(origin, host), `${origin} on ${host}`).toBe(
        true,
      )
    }
  })

  it('refuses foreign sites, rebound names, other ports, https and null', () => {
    for (const [origin, host] of [
      ['https://evil.example', 'localhost:5173'],
      ['http://attacker.example:5173', 'attacker.example:5173'],
      [
        'http://localhost.attacker.example:5173',
        'localhost.attacker.example:5173',
      ],
      ['http://localhost:5174', 'localhost:5173'],
      ['https://localhost:5173', 'localhost:5173'],
      ['null', 'localhost:5173'],
      ['http://localhost:5173', undefined],
    ] as const) {
      expect(directPageOrNoOrigin(origin, host), `${origin} on ${host}`).toBe(
        false,
      )
    }
  })
})
