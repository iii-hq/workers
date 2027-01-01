import { expect, it } from 'vitest'
import { engineWay } from './engine-way'
import { engineChoice, engineChoices } from './engines'

it.each([
  ['ws://127.0.0.1:49134', 'machine'],
  ['ws://192.168.0.11:49134', 'network'],
  ['ws://172.20.1.1:49134', 'network'],
  ['ws://172.32.1.1:49134', 'public'],
  ['ws://studio:49134', 'network'],
  ['ws://studio.local:49134', 'network'],
  ['ws://[fe80::1]:49134', 'network'],
  ['ws://100.64.0.1:49134', 'tailscale'],
  ['ws://100.127.255.1:49134', 'tailscale'],
  ['ws://100.128.0.1:49134', 'public'],
  ['ws://[fd7a:115c:a1e0::1]:49134', 'tailscale'],
  ['wss://studio.tail1234.ts.net', 'tailscale'],
  ['wss://engine.example.com', 'public'],
  ['ws://[2001:db8::1]:49134', 'public'],
  ['wss://ada.iii.cloud/_iii/ws', 'cloud'],
  ['ws://dev.localhost:49134', 'machine'],
  ['ws://localhost.:49134', 'machine'],
  ['ws://[::ffff:127.0.0.1]:49134', 'machine'],
  ['ws://studio.fritz.box:49134', 'network'],
  ['ws://studio.localdomain:49134', 'network'],
  ['ws://[::ffff:192.168.0.1]:49134', 'network'],
  ['wss://studio.tail1234.ts.net.', 'tailscale'],
  // Names that only begin like an address.
  ['wss://10.example.com', 'public'],
  ['wss://100.64.example.com', 'public'],
])('reads how %s is reached', (url, way) => {
  expect(engineWay(engineChoice({ id: 'e', name: 'E', url, addedAt: 1 }))).toBe(
    way,
  )
})

it('reaches the home engine through the console, wherever it runs', () => {
  expect(engineWay(engineChoices('ws://192.168.0.11:49134')[0])).toBe('console')
})
