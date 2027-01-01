import type { Host } from '@iii-dev/console-ui'
import { beforeEach, expect, it, vi } from 'vitest'
import { ownChat } from './own-chat'

const allowed: string[] = []
vi.mock('./api', async (load) => ({
  ...(await load<object>()),
  allowScheduleCalls: async (_host: Host, sessionId: string) => void allowed.push(sessionId),
}))

const request = { title: 'Morning check', instruction: 'i', model: 'm' }
type Send = { session_id: string; session: { title: string } }

function page(send: (payload: Send) => Promise<unknown>) {
  const opened: string[] = []
  const sent: Send[] = []
  const call = async (_id: string, payload: Send) => {
    sent.push(payload)
    return send(payload)
  }
  return { ...ownChat({ iii: { call } } as unknown as Host, (id) => opened.push(id)), opened, sent }
}

beforeEach(() => {
  allowed.length = 0
})

it('gives the permission once, to the chat it named, as soon as that exists', async () => {
  const chat = page(async ({ session_id }) => {
    expect(chat.created('s-other')).toBe(false)
    expect(chat.created(session_id)).toBe(true)
    expect(allowed).toEqual([session_id])
    return { session_id }
  })
  const sessionId = await chat.start(request)
  expect(chat.sent[0]).toMatchObject({ session_id: sessionId, session: { title: 'Morning check' } })
  expect(chat.created(sessionId)).toBe(false)
  expect(allowed).toEqual([sessionId])
  expect(new Set(chat.opened)).toEqual(new Set([sessionId]))
})

it('gives it after the send when nobody told that the chat was made', async () => {
  const chat = page(async ({ session_id }) => ({ session_id }))
  const sessionId = await chat.start(request)
  expect(allowed).toEqual([sessionId])
  expect(chat.opened).toEqual([sessionId])
})

it('leaves nothing behind when the schedule could not be sent', async () => {
  const chat = page(async () => {
    throw new Error('no model')
  })
  await expect(chat.start(request)).rejects.toThrow('no model')
  expect(chat.created(chat.sent[0].session_id)).toBe(false)
  expect(chat.created('s-next')).toBe(false)
  expect(allowed).toEqual([])
  expect(chat.opened).toEqual([])
})

it('names another chat for each send', async () => {
  const chat = page(async ({ session_id }) => ({ session_id }))
  expect(await chat.start(request)).not.toBe(await chat.start(request))
})
