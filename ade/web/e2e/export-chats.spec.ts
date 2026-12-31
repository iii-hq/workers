import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { strFromU8, unzipSync } from 'fflate'
import { expect, test } from './harness-stack'

/*
 * Export all chats against a real engine and session-manager: an attached
 * file larger than the 4 MiB the exporter reads at a time comes out byte for
 * byte, and an archived chat is in the zip though the list leaves it out.
 */
test.describe('Export all chats', () => {
  test.use({ scenario: 'streamed-text' })

  test('has every chat and the bytes of what was attached', async ({
    page,
    stack,
  }) => {
    const sha = (bytes: Uint8Array) =>
      createHash('sha256').update(bytes).digest('hex')
    // Every byte value, in no order a repeated or swapped piece would keep.
    const original = Buffer.alloc(9 * 1024 * 1024 + 7)
    for (let i = 0, x = 1; i < original.length; i++) {
      x = (x * 48271) % 2147483647
      original[i] = x & 0xff
    }
    const { session_id: sessionId } = (await stack.invoke('session::create', {
      title: 'Big: file/chat',
    })) as { session_id: string }
    const { block } = (await stack.invoke('session::put-attachment', {
      session_id: sessionId,
      name: 'data.bin',
      mime: 'application/octet-stream',
      data: original.toString('base64'),
    })) as { block: Record<string, unknown> }
    await stack.invoke('session::append', {
      session_id: sessionId,
      message: {
        role: 'user',
        content: [{ type: 'text', text: 'Here is the file' }, block],
        timestamp: Date.now(),
      },
    })
    await stack.invoke('session::archive', { session_id: sessionId })

    await page.goto(stack.consoleUrl)
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      page.getByRole('button', { name: 'Export all chats' }).click(),
    ])
    expect(download.suggestedFilename()).toMatch(/^iii-chats-.*\.zip$/)
    const entries = unzipSync(await readFile(await download.path()))
    const find = (pattern: RegExp) => {
      const path = Object.keys(entries).find((name) => pattern.test(name))
      expect(path, `${pattern} in ${Object.keys(entries)}`).toBeDefined()
      return entries[path as string]
    }

    const file = find(/\/files\/[^/]* Big file chat\/data\.bin$/)
    expect(file.length).toBe(original.length)
    expect(sha(file)).toBe(sha(original))
    const chat = JSON.parse(
      strFromU8(find(/\/json\/[^/]* Big file chat\.json$/)),
    )
    expect(chat).toMatchObject({
      format: 'iii-chat',
      id: sessionId,
      archived: true,
      messages: [{ role: 'user', text: 'Here is the file' }],
    })
    expect(strFromU8(find(/\/markdown\/[^/]* Big file chat\.md$/))).toContain(
      'Here is the file',
    )
    await expect(page.getByText('could not be read')).toHaveCount(0)
  })
})
