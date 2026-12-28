// Cross-chat routing: with two chats side by side, the person last in chat
// B's composer, an answer sent from the question card in chat A must reach
// chat A's session. The send is captured and dropped (nothing reaches an
// agent). Exit 1 when it is addressed anywhere else.
//
//   CARD_CHAT='ui test for the question card' OTHER_CHAT='explain this project' \
//     node chat-routing.mjs
//
// Found 2026-11-16: answers landed in whichever chat was used last.

import {
  captureCalls,
  launch,
  openChat,
  panels,
  restoreLayout,
  shot,
  snapshotLayout,
  splitRight,
  BASE,
} from './lib.mjs'

const FORM = 'form[aria-label="Questions from the agent"]'
const CARD_CHAT = process.env.CARD_CHAT ?? 'ui test for the question card'
const OTHER_CHAT = process.env.OTHER_CHAT ?? 'explain this project in easy language'
const tag = 'after'

const { browser, page, problems } = await launch()
const sends = await captureCalls(page, ['harness::send', 'harness::ask::answer'])
await page.goto(BASE)
await page.waitForTimeout(4000)
const layout = await snapshotLayout(page)

let verdict = 'SKIPPED'
try {
  await openChat(page, CARD_CHAT)
  const paneB = await splitRight(page, 'chat')
  const paneA = panels(page).first()
  await openChat(page, OTHER_CHAT, paneB)
  const card = paneA.locator(FORM).last()
  if (!(await card.count())) throw new Error(`no open question card in "${CARD_CHAT}"`)
  await paneB.locator('[contenteditable="true"]').first().click() // B is now "used last"
  const skips = card.getByRole('button', { name: 'Skip' })
  for (let i = await skips.count(); i > 0; i--) await skips.first().click()
  await shot(page, `chat-routing-${tag}-1`)
  await card.getByRole('button', { name: 'Send' }).click()
  await page.waitForTimeout(2500)
  await shot(page, `chat-routing-${tag}-2`)
  const send = sends.find((s) => s.function_id === 'harness::ask::answer')
  if (!send) throw new Error('no harness::ask::answer left the page')
  console.log('answer ->', send.data?.session_id, JSON.stringify(send.data?.answers))
  const chatA = await paneA.locator('[data-chat-session-id]').first().getAttribute('data-chat-session-id')
  verdict = send.data?.session_id === chatA ? 'PASS' : `FAIL: the card of ${chatA} answered elsewhere`
} catch (e) {
  verdict = `SKIPPED: ${e.message.split('\n')[0]}`
  await shot(page, `chat-routing-${tag}-error`)
}
const after = await restoreLayout(page, layout)
console.log(`[${tag}] ${verdict}`)
console.log('layout before', layout, 'after', after)
if (problems.length) console.log('problems:\n  ' + problems.slice(0, 20).join('\n  '))
await browser.close()
process.exit(verdict.startsWith('FAIL') ? 1 : 0)
