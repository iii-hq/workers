import type { ListRequest } from '../src/pages/Items/types'
import { expect, openSession, test } from './harness-stack'
import { listOf, mira, pullRequest, readingOf, serve } from './items-service'

test.use({ scenario: 'streamed-text' })

test('a pull request that a chat links to opens beside it', async ({
  page,
  stack,
}) => {
  // An address only its worker knows.
  const url = 'https://harbor.example/quay/tide/changes/7'
  const item = pullRequest('7', { url })
  // The same kind of link, where nobody is signed in.
  const elsewhere = 'https://elsewhere.example/quay/tide/pull/7'
  const service = await serve(stack, {
    'items::sources': () => ({
      sources: [
        {
          id: 'harbor:1',
          provider: 'harbor',
          name: 'Harbor',
          host: 'harbor.example',
          account: mira.id,
          me: mira.id,
          kinds: ['pull_request'],
          states: ['open'],
          filters: [],
          sorts: ['updated'],
          paths: { pull_request: ['/{scope}/changes/{key}'] },
        },
      ],
    }),
    'items::list': (request: ListRequest) => listOf([item], request),
    'items::read': () => readingOf(item),
  })
  try {
    await stack.invoke('session::append', {
      session_id: stack.ready.session.id,
      message: {
        role: 'assistant',
        provider: 'made-up',
        model: 'made-up',
        timestamp: Date.now(),
        stop_reason: 'end',
        content: [
          {
            type: 'text',
            text: `Look at [the wider quay](${url}), not at [the old one](${elsewhere}).`,
          },
        ],
        usage: { input: 1, output: 1 },
      },
    })
    await page.setViewportSize({ width: 1440, height: 900 })
    await openSession(page, stack)
    const chat = page.locator(
      `[data-chat-session-id="${stack.ready.session.id}"]`,
    )
    const link = chat.getByRole('link', { name: 'the wider quay' })
    await expect(link).toHaveAttribute('href', url)
    // The accounts are read because of the link, before anybody clicks.
    await expect
      .poll(() => service.asked('items::sources').length)
      .toBeGreaterThan(0)

    // Nobody can show that one here: the website has it.
    await page
      .context()
      .route('https://elsewhere.example/**', (route) =>
        route.fulfill({ body: 'The website' }),
      )
    const website = page.waitForEvent('popup')
    await chat.getByRole('link', { name: 'the old one' }).click()
    const tab = await website
    await expect(tab).toHaveURL(elsewhere)
    await tab.close()
    await expect(page.locator('[data-item-pane]')).toHaveCount(0)

    await link.click()
    await expect(page.locator('[data-item-pane]')).toContainText(
      'What #7 is for.',
    )
    // Beside the chat, which stays.
    await expect(link).toBeVisible()
    expect(service.asked('items::read')[0]).toEqual({ id: item.id })
    expect(page.context().pages()).toHaveLength(1)
  } finally {
    await service.stop()
  }
})
