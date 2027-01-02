import { HostError } from '@iii-dev/native-ui/testing'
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
  let bytes = 0
  return {
    heard,
    ended,
    calls: {
      'voice::begin': () => {
        begun += 1
        bytes = 0
        return { id: `r${begun}`, words: why === '', why }
      },
      'voice::audio': (p: { id: string; seq: number; last: boolean; pcm16: string }) => {
        heard.push({ id: p.id, seq: p.seq, last: p.last })
        bytes += Buffer.from(p.pcm16, 'base64').length
        return { ok: true }
      },
      'voice::end': (p: { id: string; as: string }) => {
        ended.push(p)
        const voice = { ...SPOKEN, seconds: Math.max(1, Math.floor(bytes / 32_000)) }
        return p.as === 'voice' ? { voice } : p.as === 'words' ? { text: SPOKEN.words } : {}
      },
    } as Record<string, (p: any) => unknown>,
  }
}
async function general(w: World = world(), more = listener().calls, ui: Record<string, unknown> = {}) {
  w.status = { ...w.status, can: { ...w.status.can, voice: true } }
  const opened = await open(w, ui, more)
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
    const { id, ...sent } = did('message::send')[0]
    expect([did('message::send').length, typeof id, sent]).toEqual([
      1,
      'string',
      { conversation: 'general', thread: null, text: '', voice: SPOKEN },
    ])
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

  test('that waits for the person becomes a file before the worker throws it away', async () => {
    for (const then of ['send-spoken', 'words', 'throw-away']) {
      const w = world()
      const { ended, calls } = listener()
      let away = true
      const { host, did } = await general(w, {
        ...calls,
        'file::drop': () => ({}),
        'voice::end': (p: { id: string; as: string }) => {
          if (away) throw new HostError('NOT_READY', 'NOT_READY: The team is away.')
          return calls['voice::end'](p)
        },
      })
      await tap(host, 'speak')
      await host.tick(301_000)
      await host.tick(4 * 60_000)
      expect([did('voice::end').length, ended]).toEqual([1, []])
      away = false
      await host.tick(31_000)
      expect(ended).toEqual([{ id: 'r1', as: 'voice' }])
      expect([has(host, 'waves'), did('file::drop')]).toEqual([true, []])
      if (then === 'words') await host.select('as', 1)
      await tap(host, then === 'words' ? 'send-spoken' : then)
      // Asked for once. Its file stays only with a message.
      expect(ended.filter((e) => e.as !== 'drop')).toEqual([{ id: 'r1', as: 'voice' }])
      expect([did('message::send').length, did('file::drop')]).toEqual(
        then === 'send-spoken' ? [1, []] : [0, [{ id: 'v1' }]],
      )
      if (then === 'words') expect(host.prop('message', 'value')).toBe('We ship on Thursday')
    }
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
    expect(did('message::send')).toMatchObject([{ thread: 'm', voice: { file: 'v1' } }])
    const none = world()
    const bare = await open(none)
    await bare.host.itemPress('conversations', 'general')
    await bare.host.tick(20)
    expect(has(bare.host, 'speak')).toBe(false)
  })

  test('with no words heard it says so and stays, and can go as a voice message', async () => {
    const why = 'No words were heard. Send it as a voice message, or say it again.'
    for (const none of [{ text: '' }, new HostError('NO_WORDS', `NO_WORDS: ${why}`)]) {
      const { calls } = listener()
      const { host, did } = await general(world(), {
        ...calls,
        'voice::end': (p: { as: string }) => {
          if (p.as !== 'words') return calls['voice::end'](p)
          if (none instanceof HostError) throw none
          return none
        },
      })
      await tap(host, 'speak')
      await host.speak(3_000)
      await host.select('as', 1)
      await tap(host, 'send-spoken')
      expect([host.prop('note', 'text'), has(host, 'waves'), did('message::send')]).toEqual([why, true, []])
      await host.select('as', 0)
      await tap(host, 'send-spoken')
      expect([did('message::send').length, has(host, 'waves')]).toEqual([1, false])
    }
  })

  test('goes once, also when the answer to it was lost', async () => {
    const { calls } = listener()
    let answers = false
    const sent = {
      'message::send': () => {
        if (!answers) throw new HostError('timeout', "The engine didn't answer in time")
        return { message: message('v', 9, '') }
      },
    }
    const { host, did } = await general(world(), { ...calls, ...sent })
    const ids = () => did('message::send').map((p) => p.id)
    await tap(host, 'speak')
    await host.speak(1_000)
    await tap(host, 'send-spoken')
    expect([host.prop('note', 'text'), has(host, 'waves')]).toEqual(['The chat does not answer now.', true])
    answers = true
    await tap(host, 'send-spoken')
    await tap(host, 'speak')
    await tap(host, 'send-spoken')
    expect([ids().length, ids()[0] === ids()[1], ids()[1] === ids()[2]]).toEqual([3, true, false])
  })

  test('that could not go as a voice message can still be words', async () => {
    const w = world()
    const { calls } = listener()
    let ended: string | null = null
    const { host, did } = await general(w, {
      ...calls,
      // The worker has it as one thing or as the other.
      'voice::end': (p: { as: string }) => {
        if (ended && ended !== p.as) throw new HostError('NOT_FOUND', 'NOT_FOUND: This recording is over.')
        ended = p.as
        return calls['voice::end'](p)
      },
    })
    w.failing['message::send'] = 'You are not in this channel.'
    await tap(host, 'speak')
    await host.speak(1_000)
    await tap(host, 'send-spoken')
    expect(host.prop('note', 'text')).toBe('You are not in this channel.')
    await host.select('as', 1)
    await tap(host, 'send-spoken')
    expect([did('message::send').length, host.prop('message', 'value')]).toEqual([1, 'We ship on Thursday'])
  })

  test('two taps are one, also while the app asks whether it may', async () => {
    const w = world()
    w.mayHear = false
    let yes = (_: boolean) => {}
    const mic = () =>
      new Promise<boolean>((done) => {
        yes = done
      })
    const { host, did } = await general(w, listener().calls, { mic })
    await tap(host, 'speak')
    await tap(host, 'speak')
    yes(true)
    await host.tick(50)
    expect([has(host, 'waves'), did('voice::begin').length, host.recordings.at(-1)?.ended, host.toasts]).toEqual([
      true,
      1,
      null,
      [],
    ])
  })

  test('whose end did not get to the worker is not sent as if it was whole', async () => {
    const { host, did } = await general(world(), { ...listener().calls, 'voice::end': () => ({ voice: SPOKEN }) })
    await tap(host, 'speak')
    // The worker has three seconds of it.
    await host.speak(6_000)
    await tap(host, 'send-spoken')
    expect([host.prop('note', 'text'), has(host, 'waves'), did('message::send')]).toEqual([
      'Your machine could not be reached: the last of it is missing.',
      true,
      [],
    ])
    // The person knows it now.
    await tap(host, 'send-spoken')
    expect([did('message::send').length, has(host, 'waves')]).toEqual([1, false])
  })

  test('no other message is edited meanwhile: the words would go into it', async () => {
    const w = world()
    w.messages = [message('c', 3, 'mine', { person: { name: 'ana', display_name: 'Ana' } })]
    const { host } = await general(w)
    await tap(host, 'speak')
    await host.tick(1_000)
    await host.itemPress('messages', 'c', { testTag: 'menu' })
    await tap(host, 'menu-edit')
    expect([has(host, 'cancel-edit'), has(host, 'waves'), host.toasts.at(-1)?.text]).toEqual([
      false,
      true,
      'Send what you say first, or throw it away.',
    ])
    await host.select('as', 1)
    await tap(host, 'send-spoken')
    expect(host.prop('message', 'value')).toBe('We ship on Thursday')
  })
})

describe('a recording goes on', () => {
  const sizes: [string, object, object][] = [
    ['a window made narrower', ['wide', 'web', 1368, 900], ['compact', 'web', 390, 800]],
    ['one with no room for a thread beside', ['wide', 'web', 1368, 900], ['wide', 'web', 800, 900]],
    ['a phone that is turned', ['compact', 'ios', 390, 800], ['wide', 'ios', 850, 390]],
    ['a phone that is opened', ['compact', 'ios', 466, 624], ['compact', 'ios', 669, 813]],
    ['one that is closed', ['wide', 'ios', 879, 648], ['compact', 'ios', 466, 624]],
    ['a tablet with another app beside', ['wide', 'ios', 1180, 820], ['compact', 'ios', 400, 820]],
  ].map(([name, ...both]) => {
    const [from, to] = (both as [string, string, number, number][]).map(([windowClass, platform, width, height]) => ({
      ...{ windowClass, platform, width, height },
    }))
    return [name as string, from, to]
  })
  for (const thread of [false, true])
    test.each(sizes)(`in ${thread ? 'a thread' : 'a conversation'}, in %s`, async (_, from, to) => {
      const w = world()
      const replies = { count: 1, unread: 0, last_at: 2, people: w.people }
      w.messages = [message('m', 3, 'hello', { replies }), message('r', 4, 'hi', { thread: 'm' })]
      const { ended, calls } = listener()
      const { host, did } = await general(w, calls)
      await host.env(from)
      await host.tick(50)
      if (thread) {
        await host.itemPress('messages', 'm', { testTag: 'answers' })
        await host.tick(20)
      }
      await host.press((host.findAll('speak').at(-1) as { id: number }).id)
      await host.speak(3_000)
      await host.env(to)
      await host.tick(3_000)
      expect([has(host, 'waves'), ended, host.recordings.at(-1)?.ended]).toEqual([true, [], null])
      await tap(host, 'throw-away')
      await host.press((host.findAll('speak').at(-1) as { id: number }).id)
      await host.speak(3_000)
      await tap(host, 'send-spoken')
      expect(did('message::send')).toMatchObject([{ thread: thread ? 'm' : null, voice: SPOKEN }])
    })

  test('no longer than the person is in the thread', async () => {
    const w = world()
    w.messages = [message('m', 3, 'hello')]
    const { ended, calls } = listener()
    const { host } = await general(w, calls)
    await host.itemPress('messages', 'm', { testTag: 'menu' })
    await tap(host, 'menu-reply')
    await host.press((host.findAll('speak').at(-1) as { id: number }).id)
    await host.speak(1_000)
    await host.back()
    await host.tick(50)
    expect([ended, host.recordings.at(-1)?.ended === null]).toEqual([[{ id: 'r1', as: 'drop' }], false])
  })
})

describe('who would write it down and is not on this machine', () => {
  const ask = { service: 'elevenlabs', name: 'ElevenLabs' }
  const calls = (agreed: () => unknown) => ({
    ...listener().calls,
    'voice::begin': () => ({ id: 'r1', words: false, why: '', ask }),
    'voice::agree': agreed,
  })
  const line = (host: Host) => [host.prop('said', 'text'), has(host, 'let-it'), host.prop('as', 'visible')]
  const ASKS = 'To write the words down, the sound goes to ElevenLabs.'

  test('gets nothing before the person said so, and then the words come', async () => {
    const { host, did, say } = await general(
      world(),
      calls(() => ({ words: true, why: '' })),
    )
    await tap(host, 'speak')
    await host.speak(1_000)
    // It is recorded all the same, and only the words wait.
    expect([line(host), did('voice::audio').length > 0]).toEqual([[ASKS, true, false], true])
    await tap(host, 'let-it')
    expect([did('voice::agree'), has(host, 'let-it'), host.prop('as', 'visible')]).toEqual([
      [{ id: 'r1', service: 'elevenlabs' }],
      false,
      true,
    ])
    await say(words(1, 'We ship on'))
    expect(host.prop('said', 'text')).toBe('We ship on')
  })

  test('leaves "Voice" chosen, also when the words were chosen before that was known', async () => {
    let begin = (_: unknown) => {}
    const { host, did } = await general(world(), {
      ...calls(() => ({ words: true, why: '' })),
      'voice::begin': () =>
        new Promise((done) => {
          begin = done
        }),
    })
    await tap(host, 'speak')
    await host.select('as', 1)
    begin({ id: 'r1', words: false, why: '', ask })
    await host.speak(1_000)
    await tap(host, 'send-spoken')
    expect(did('message::send').length).toBe(1)
  })

  test('is not needed for a voice message, and says why when it can not after all', async () => {
    let fails = true
    const { host, did } = await general(
      world(),
      calls(() => {
        if (fails) throw new HostError('NOT_KEPT', 'NOT_KEPT: This could not be kept.')
        return { words: false, why: 'ElevenLabs does not answer.' }
      }),
    )
    await tap(host, 'speak')
    await host.speak(3_000)
    await tap(host, 'let-it')
    expect([line(host), host.toasts.at(-1)?.text]).toEqual([[ASKS, true, false], 'This could not be kept.'])
    fails = false
    await tap(host, 'let-it')
    expect(line(host)).toEqual(['ElevenLabs does not answer.', false, false])
    await tap(host, 'send-spoken')
    expect(did('message::send')).toMatchObject([{ voice: SPOKEN }])
    // Of the next recording it is asked again: there was no yes that was kept.
    await tap(host, 'speak')
    expect(line(host)).toEqual([ASKS, true, false])
  })
})
