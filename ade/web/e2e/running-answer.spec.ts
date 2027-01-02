import { expect, openSession, test } from './harness-stack'

test.use({ scenario: 'streamed-text' })

test('a running answer reaches the page as its new text, and its end whole', async ({
  page,
  stack,
}) => {
  // What the engine sends this page about the answer, in order.
  const sent: { event: string; text?: string; streaming?: boolean }[] = []
  page.on('websocket', (socket) =>
    socket.on('framereceived', ({ payload }) => {
      const frame = String(payload)
      const event = /session_on-message-(streamed|updated)_live/.exec(
        frame,
      )?.[1]
      if (!event) return
      const output = find(JSON.parse(frame), 'output') as {
        entry_id?: string
        changes?: { append?: string; block?: { text: string } }[]
        message?: { streaming?: boolean; content: { text: string }[] }
      } | null
      if (output?.entry_id !== 'answer') return
      const [change] = output.changes ?? []
      sent.push({
        event,
        text:
          change?.append ??
          change?.block?.text ??
          output.message?.content[0]?.text,
        ...(output.message ? { streaming: !!output.message.streaming } : {}),
      })
    }),
  )
  await openSession(page, stack)
  const session_id = stack.ready.session.id
  // The page leaves whole copies out once the engine confirmed that observer.
  await expect
    .poll(async () => {
      const { observers } = (await stack.invoke('engine::observers::list', {
        include_internal: true,
      })) as { observers: unknown[] }
      return observers.filter((observer) => {
        const row = JSON.stringify(observer)
        return row.includes(session_id) && row.includes('"$ne":true')
      }).length
    })
    .toBe(1)

  // The answer, written as the harness writes one.
  await stack.invoke('session::append', {
    session_id,
    entry_id: 'answer',
    message: {
      role: 'assistant',
      content: [],
      stop_reason: 'end',
      streaming: true,
      model: 'm',
      provider: 'p',
      timestamp: Date.now(),
    },
  })
  const shown = page.locator(`[data-chat-session-id="${session_id}"]`)
  const write = (text: string, last = false) =>
    stack.invoke('session::update-message', {
      session_id,
      entry_id: 'answer',
      content: [{ type: 'text', text }],
      ...(last ? { stop_reason: 'end' } : { streaming: true }),
    })
  // Each is on show before the next is written: the engine may swap two that
  // follow each other at once, and the page then reads the message instead.
  await write('The beds get')
  await expect(shown).toContainText('The beds get')
  await write('The beds get water 👋🏽')
  await expect(shown).toContainText('The beds get water 👋🏽')
  await write('The beds get water 👋🏽 first.', true)
  await expect(shown).toContainText('The beds get water 👋🏽 first.')

  expect(sent).toEqual([
    { event: 'streamed', text: 'The beds get' },
    { event: 'streamed', text: ' water 👋🏽' },
    {
      event: 'updated',
      text: 'The beds get water 👋🏽 first.',
      streaming: false,
    },
  ])
})

/** The first value under `key`, however deep the engine wrapped it. */
function find(value: unknown, key: string): unknown {
  if (typeof value !== 'object' || value === null) return null
  if (key in value) return (value as Record<string, unknown>)[key]
  for (const inner of Object.values(value)) {
    const found = find(inner, key)
    if (found) return found
  }
  return null
}
