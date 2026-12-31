import { describe, expect, test } from 'vitest'
import { message, open, type World, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']

const tap = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}
const has = (host: Host, tag: string) => host.findAll(tag).length > 0
const SPOKEN = { file: 'v1', seconds: 3, peaks: [10, 90], words: 'We ship on Thursday' }

/** A worker that takes the sound, and writes the words down when it can. */
function listener(why = '') {
  const heard: { id: string; seq: number; last: boolean }[] = []
  const ended: { id: string; as: string }[] = []
  let begun = 0
  return {
    heard,
    ended,
    calls: {
      'voice::begin': () => {
        begun += 1
        return { id: `r${begun}`, words: why === '', why }
      },
      'voice::audio': (p: { id: string; seq: number; last: boolean; pcm16: string }) => {
        heard.push({ id: p.id, seq: p.seq, last: p.last })
        return { ok: true }
      },
      'voice::end': (p: { id: string; as: string }) => {
        ended.push(p)
        return p.as === 'voice' ? { voice: SPOKEN } : p.as === 'words' ? { text: SPOKEN.words } : {}
      },
    } as Record<string, (p: any) => unknown>,
  }
}
async function general(w: World = world(), more = listener().calls) {
  w.status = { ...w.status, can: { ...w.status.can, voice: true } }
  const opened = await open(w, {}, more)
  await opened.host.itemPress('conversations', 'general')
  await opened.host.tick(20)
  return { ...opened, w }
}
const words = (seq: number, said: string, id = 'r1') =>
  ({ type: 'voice', id, seq, words: said, seconds: seq, level: 50 }) as never

describe('speaking', () => {
  test('the sound goes to the worker by itself, the words come as they are said, and it is sent alone', async () => {
    const { heard, ended, calls } = listener()
    const { host, did, say } = await general(world(), calls)
    await host.type('message', 'not sent yet')
    await tap(host, 'speak')
    expect([has(host, 'waves'), has(host, 'message'), host.prop('how-long', 'text')]).toEqual([true, false, '0:00'])
    expect(did('voice::begin')).toEqual([{ conversation: 'general', words: true }])
    await host.speak(3_000)
    expect(host.prop('how-long', 'text')).toBe('0:03')
    expect(heard.length).toBeGreaterThan(2)
    expect(new Set(heard.map((h) => h.id))).toEqual(new Set(['r1']))
    await say(words(2, 'We ship on'))
    // An older one that comes late says nothing, and neither does another recording.
    await say(words(1, 'We'))
    await say(words(9, 'Other', 'r0'))
    expect(host.prop('said', 'text')).toBe('We ship on')
    await tap(host, 'send-spoken')
    expect([heard.at(-1)?.last, ended]).toEqual([true, [{ id: 'r1', as: 'voice' }]])
    expect(did('message::send')).toEqual([{ conversation: 'general', thread: null, text: '', voice: SPOKEN }])
    expect([has(host, 'waves'), host.prop('message', 'value')]).toEqual([false, 'not sent yet'])
  })

  test('as words it goes into the field, to be looked over', async () => {
    const { ended, calls } = listener()
    const { host, did } = await general(world(), calls)
    await host.type('message', 'Bia,')
    await tap(host, 'speak')
    await host.tick(1_000)
    await host.select('as', 1)
    await tap(host, 'send-spoken')
    expect([ended, did('message::send')]).toEqual([[{ id: 'r1', as: 'words' }], []])
    expect(host.prop('message', 'value')).toBe('Bia, We ship on Thursday')
  })

  test('without somebody who writes it down there is only the voice, and it says why', async () => {
    const why = 'The voice worker is not on this engine.'
    const { host } = await general(world(), listener(why).calls)
    await tap(host, 'speak')
    expect([host.prop('as', 'visible'), host.prop('said', 'text')]).toEqual([false, why])
  })

  test('is thrown away with the bin, and when the person goes elsewhere', async () => {
    const { ended, calls } = listener()
    const { host, did } = await general(world(), calls)
    await tap(host, 'speak')
    await tap(host, 'throw-away')
    expect([ended, has(host, 'waves'), has(host, 'message')]).toEqual([[{ id: 'r1', as: 'drop' }], false, true])
    expect(host.recordings.at(-1)?.ended?.reason).toBe('stopped')
    await tap(host, 'speak')
    await host.itemPress('conversations', 'secret')
    await host.tick(50)
    expect([ended.at(-1), host.recordings.at(-1)?.ended === null]).toEqual([{ id: 'r2', as: 'drop' }, false])
    expect(did('message::send')).toEqual([])
  })

  test('is five minutes at most, and what was said until then can be sent', async () => {
    const { ended, calls } = listener()
    const { host, did } = await general(world(), calls)
    await tap(host, 'speak')
    expect(host.recordings[0].seconds).toBe(300)
    await host.tick(301_000)
    expect([host.prop('note', 'text'), host.prop('how-long', 'text')]).toEqual([
      'Five minutes is the most. Send it, or throw it away.',
      '5:00',
    ])
    await tap(host, 'send-spoken')
    expect([ended, did('message::send').length]).toEqual([[{ id: 'r1', as: 'voice' }], 1])
  })

  test('that ends because the person left the app says so', async () => {
    const { host } = await general()
    await tap(host, 'speak')
    await host.endRecording('left')
    await host.tick(20)
    expect([host.prop('note', 'text'), has(host, 'waves')]).toEqual(['The recording stopped when you left.', true])
  })

  test('without the microphone it says how to allow it', async () => {
    const w = world()
    w.mayHear = false
    const { ended, calls } = listener()
    w.status = { ...w.status, can: { ...w.status.can, voice: true } }
    const { host, did } = await open(w, { mic: () => false }, calls)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    await tap(host, 'speak')
    expect(host.toasts.at(-1)?.text).toBe(
      'The microphone is not allowed. Allow Team chat to use it when you are asked, or in the settings.',
    )
    expect([has(host, 'message'), did('voice::begin'), ended]).toEqual([true, [], []])
  })

  test('is not lost when it could not go, and can be sent again', async () => {
    const { calls } = listener()
    let answers = false
    const more = {
      ...calls,
      'voice::end': (p: { as: string }) => {
        if (!answers) throw new Error('NO_ANSWER: Nobody wrote it down. Send it as a voice message.')
        return calls['voice::end'](p)
      },
    }
    const { host, did, w } = await general(world(), more)
    await tap(host, 'speak')
    await host.tick(1_000)
    await tap(host, 'send-spoken')
    expect([host.prop('note', 'text'), has(host, 'waves')]).toEqual([
      'Nobody wrote it down. Send it as a voice message.',
      true,
    ])
    answers = true
    w.failing['message::send'] = 'You are not in this channel.'
    await tap(host, 'send-spoken')
    expect([host.prop('note', 'text'), has(host, 'waves')]).toEqual(['You are not in this channel.', true])
    w.failing = {}
    await tap(host, 'send-spoken')
    expect([did('message::send').length, has(host, 'waves')]).toEqual([2, false])
  })

  test('that the worker does not take is told, and records nothing on', async () => {
    const w = world()
    const { host } = await general(w)
    w.failing['voice::begin'] = 'You are not in this channel.'
    await tap(host, 'speak')
    expect([host.toasts.at(-1)?.text, has(host, 'message')]).toEqual(['You are not in this channel.', true])
    expect(host.recordings.at(-1)?.ended).not.toBeNull()
  })

  test('in a thread it goes there, and is not offered where the worker takes none', async () => {
    const w = world()
    w.messages = [message('m', 3, 'hello')]
    const { host, did } = await general(w)
    await host.itemPress('messages', 'm', { testTag: 'menu' })
    await tap(host, 'menu-reply')
    await host.press(host.findAll('speak')[1].id)
    await host.tick(20)
    await tap(host, 'send-spoken')
    expect(did('message::send')).toMatchObject([{ thread: 'm', voice: SPOKEN }])
    const none = world()
    const bare = await open(none)
    await bare.host.itemPress('conversations', 'general')
    await bare.host.tick(20)
    expect(has(bare.host, 'speak')).toBe(false)
  })
})
