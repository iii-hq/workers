import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { EngineText, isRemoteAddress, saysAddress } from './EngineAddress'

const REMOTE = [
  'wss://iii.example.com/ws',
  'iii.example.com',
  'iii.example.com:1234',
  '100.64.0.7:49134',
  'ws://192.168.1.206:49134',
  'my-dev.iii.cloud/_iii/ws',
  '[fd7a::1]:49134',
]

describe('an engine’s address', () => {
  // The switcher shows it without its scheme.
  it('is told from this machine’s, with a scheme or without', () => {
    for (const address of REMOTE)
      expect(isRemoteAddress(address), address).toBe(true)
    for (const address of [
      'localhost:49134',
      'ws://127.0.0.1:49134',
      '[::1]:49134',
      'Through this ADE',
      '',
    ])
      expect(isRemoteAddress(address), address).toBe(false)
  })

  it('is covered in names, titles and messages, however it is written', () => {
    for (const address of REMOTE) {
      const host = new URL(
        address.includes('://') ? address : `ws://${address}`,
      ).hostname.replace(/^\[|\]$/g, '')
      for (const text of [
        address,
        host,
        `Connecting to ${address}.`,
        `Couldn’t switch to ${host}`,
        `Unable to reach the engine at ${host}:49134. Check it.`,
      ]) {
        const html = renderToStaticMarkup(
          <EngineText text={text} address={address} />,
        )
        expect(html, text).not.toContain(host)
        expect(html, text).toContain('data-private="hidden"')
      }
    }
  })

  // The Workers page has it from the compose file, variables and all.
  it('is covered before its variables are filled in, and when it is broken', () => {
    for (const address of [
      'ws://100.64.0.7:${III_ENGINE_PORT:-49134}',
      'ws://100.64.0.7:${III_ENGINE_PORT}',
      'ws://${III_ENGINE_HOST:-100.64.0.7}:49134',
      'ws://100.64.0.7:port',
      'ws://100.64.0.7:${A:-${B}}',
      'ws://localhost:$P@100.64.0.7',
    ]) {
      const html = renderToStaticMarkup(
        <EngineText text={address} address={address} />,
      )
      expect(html, address).not.toContain('100.64.0.7')
      expect(html, address).toContain('data-private="hidden"')
    }
    for (const address of [
      'ws://127.0.0.1:${III_ENGINE_PORT:-49134}',
      'ws://localhost:${III_ENGINE_PORT}',
      'ws://127.0.0.1:port',
      'ws://localhost:$PORT',
    ])
      expect(isRemoteAddress(address), address).toBe(false)
  })

  it('is a word of its own, not a part of one', () => {
    const html = renderToStaticMarkup(
      <EngineText text="A machine called mac." address="ws://mac:49134" />,
    )
    expect(html).toMatch(/^A machine called <span data-private="hidden"/)
    expect(saysAddress('Studio-mac', 'ws://mac:49134')).toBe(false)
  })

  it('leaves a name its owner chose, also when the address begins with it', () => {
    const address = 'wss://my-dev.iii.cloud/_iii/ws'
    expect(saysAddress('my-dev', address)).toBe(false)
    expect(saysAddress('my-dev.iii.cloud', address)).toBe(true)
    expect(
      renderToStaticMarkup(<EngineText text="my-dev" address={address} />),
    ).toBe('my-dev')
  })
})
