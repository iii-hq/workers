import { afterEach, describe, expect, it, vi } from 'vitest'
import { MIC_INSECURE, micUnavailableReason, startCapture } from './capture'

afterEach(() => vi.unstubAllGlobals())

describe('microphone on an insecure page', () => {
  it('names the https requirement instead of a vague failure', async () => {
    // Safari on a LAN http:// address: no secure context, no mediaDevices.
    vi.stubGlobal('window', { isSecureContext: false })
    vi.stubGlobal('navigator', {})
    expect(micUnavailableReason()).toBe(MIC_INSECURE)
    await expect(startCapture({ onChunk: () => {} })).rejects.toThrow(MIC_INSECURE)
  })

  it('reports nothing on a secure page with a microphone API', () => {
    vi.stubGlobal('window', { isSecureContext: true })
    vi.stubGlobal('navigator', { mediaDevices: { getUserMedia: async () => ({}) } })
    expect(micUnavailableReason()).toBeNull()
  })
})
