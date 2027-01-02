import { expect, openSession, test } from './harness-stack'

test.use({ scenario: 'streamed-text' })

test('a long output is fetched when its row is opened, not with the chat, its group or live', async ({
  page,
  stack,
}) => {
  const session_id = stack.ready.session.id
  const append = (entry_id: string, message: Record<string, unknown>) =>
    stack.invoke('session::append', {
      session_id,
      entry_id,
      message: { ...message, timestamp: Date.now() },
    })
  // Three file reads, the last one a step of its own: that one is on the page
  // whole where nobody asks for less.
  const read = async (step: string, files: string[]) => {
    await append(`${step}-calls`, {
      role: 'assistant',
      stop_reason: 'function_call',
      model: 'm',
      provider: 'p',
      content: files.map((file) => ({
        type: 'function_call',
        id: `call-${file}`,
        function_id: 'coder::read-file',
        arguments: {
          paths: ['a', 'b'].map((half) => `/work/${file}-${half}.txt`),
        },
      })),
    })
    for (const file of files) {
      const lines = `a line of ${file}\n`.repeat(400)
      const results = ['a', 'b'].map((half) => ({
        path: `/work/${file}-${half}.txt`,
        success: true,
        content: `start\n${lines}middle of ${file}\n${lines}end`,
      }))
      await append(`${file}-result`, {
        role: 'function_result',
        function_call_id: `call-${file}`,
        function_id: 'coder::read-file',
        is_error: false,
        details: { results },
        content: [{ type: 'text', text: JSON.stringify({ results }) }],
      })
    }
  }
  await append('ask', {
    role: 'user',
    content: [{ type: 'text', text: 'Read the three files' }],
  })
  await read('first', ['beds', 'seeds'])
  await read('second', ['tools'])
  await append('answer', {
    role: 'assistant',
    stop_reason: 'end',
    model: 'm',
    provider: 'p',
    content: [{ type: 'text', text: 'All three are read.' }],
  })

  const arrived = new Set<string>()
  page.on('websocket', (socket) =>
    socket.on('framereceived', ({ payload }) => {
      const frame = String(payload)
      for (const [, file] of frame.matchAll(/middle of (\w+)/g))
        if (file) arrived.add(file)
    }),
  )
  await openSession(page, stack)
  const chat = page.locator(`[data-chat-session-id="${session_id}"]`)
  await expect(chat).toContainText('All three are read.')
  expect([...arrived]).toEqual([])

  const calls = chat.locator('[data-message-role="function-call"]')
  await chat.locator('.chat-tool-group__head').click()
  await expect(calls).toHaveCount(3)
  // What the whole output would say.
  for (const row of await calls.all())
    await expect(row).toContainText('2 results')
  expect([...arrived]).toEqual([])

  await calls.first().locator('[data-message-action="toggle-caret"]').click()
  await expect(calls.first()).toContainText('middle of beds')
  expect([...arrived]).toEqual(['beds'])

  // One that arrives while the chat is open, once the engine has confirmed
  // the observer that leaves whole results out.
  await expect
    .poll(async () => {
      const { observers } = (await stack.invoke('engine::observers::list', {
        include_internal: true,
      })) as { observers: unknown[] }
      return observers.filter((observer) => {
        const row = JSON.stringify(observer)
        return (
          row.includes(session_id) &&
          row.includes('on-message-added') &&
          row.includes('"$nin"')
        )
      }).length
    })
    .toBe(1)
  await read('third', ['weeds'])
  await expect(calls.last()).toContainText('2 results')
  expect([...arrived]).toEqual(['beds'])
  await calls.last().locator('[data-message-action="toggle-caret"]').click()
  await expect(calls.last()).toContainText('middle of weeds')
  expect([...arrived]).toEqual(['beds', 'weeds'])
})
