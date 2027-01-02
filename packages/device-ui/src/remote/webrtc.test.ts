import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { RemoteApi } from './api'
import { playWebRtc } from './webrtc'

class Connection {
  static last: Connection
  iceGatheringState = 'complete'
  connectionState = 'new'
  localDescription = { sdp: 'v=0' }
  onconnectionstatechange = () => {}
  setRemoteDescription = vi.fn(async () => {})
  constructor() {
    Connection.last = this
  }
  addTransceiver() {
    return {}
  }
  async createOffer() {}
  async setLocalDescription() {}
  addEventListener() {}
  removeEventListener() {}
  close() {}
}

beforeEach(() => {
  vi.stubGlobal('window', globalThis)
  vi.stubGlobal('document', {
    createElement: () => ({ style: {}, setAttribute() {}, remove() {} }),
    body: { append() {} },
  })
  vi.stubGlobal('RTCPeerConnection', Connection)
  vi.stubGlobal('RTCRtpReceiver', { getCapabilities: () => null })
})
afterEach(() => vi.unstubAllGlobals())

/** A device whose answer to the offer comes when the test says so. */
function slow() {
  let answer = (_: string) => {}
  const rtcOffer = vi.fn(
    () =>
      new Promise<string>((done) => {
        answer = done
      }),
  )
  const rtcClose = vi.fn(async () => {})
  const api = { rtcSettings: async () => ({ ice_servers: [], ice_transport_policy: 'all' }), rtcOffer, rtcClose }
  return { api: api as unknown as RemoteApi, rtcOffer, rtcClose, answer: () => answer('v=0') }
}

describe('playWebRtc', () => {
  it('closes a picture again that was answered after nobody looked any more', async () => {
    const { api, rtcOffer, rtcClose, answer } = slow()
    const stop = new AbortController()
    const played = playWebRtc(api, 'one', () => {}, stop.signal)
    await vi.waitFor(() => expect(rtcOffer).toHaveBeenCalled())
    stop.abort()
    await played
    expect(rtcClose).toHaveBeenCalledTimes(1)
    answer()
    await vi.waitFor(() => expect(rtcClose).toHaveBeenCalledTimes(2))
    expect(Connection.last.setRemoteDescription).not.toHaveBeenCalled()
  })

  it('leaves nothing behind on the signal when the connection failed', async () => {
    const { api, rtcOffer } = slow()
    const { signal } = new AbortController()
    const add = vi.spyOn(signal, 'addEventListener')
    const remove = vi.spyOn(signal, 'removeEventListener')
    const played = playWebRtc(api, 'one', () => {}, signal)
    await vi.waitFor(() => expect(rtcOffer).toHaveBeenCalled())
    Connection.last.connectionState = 'failed'
    Connection.last.onconnectionstatechange()
    await expect(played).rejects.toThrow('failed')
    expect(add).toHaveBeenCalledOnce()
    expect(remove).toHaveBeenCalledWith('abort', add.mock.calls[0][1])
  })
})
