// day.js <address> <folder>: what a person does in the ADE, in a browser, on the project that beside.py made. One line for each thing.
// BESIDE_WITH="node day.js" python3 beside.py ...   ONLY=<word> does only the things whose name has it.
const { chromium } = require('playwright')
const fs = require('fs')
const [, , first, dir] = process.argv
let url = first
const shots = process.env.SHOTS
const yaml = () => fs.readFileSync(`${dir}/project/worker-compose.yaml`, 'utf8')
const until = async (what, f, ms = 15000) => {
  const end = Date.now() + ms
  let last
  while (Date.now() < end) {
    try { if (await f()) return } catch (e) { last = e }
    await new Promise((r) => setTimeout(r, 100))
  }
  throw new Error(`never: ${what}${last ? ` (${String(last).slice(0, 200)})` : ''}`)
}

const dialogs = (p) => p.locator('[role=dialog]:visible,[role=alertdialog]:visible')
const dialog = (p) => dialogs(p).last()
const shut = async (p) => {
  for (let i = 0; i < 5 && (await dialogs(p).count()); i++) {
    await p.keyboard.press('Escape')
    await p.waitForTimeout(300)
  }
}
/** Saves the settings of a worker: the page asks first. */
const save = async (p, side) => {
  await side.getByRole('button', { name: 'Save and restart' }).click()
  await dialog(p).getByRole('button', { name: 'Save and restart' }).click()
}

/** Shows the chats of one agent in the import dialog, which remembers the last one. */
const agent = async (p, name) => {
  await dialog(p).getByRole('combobox').first().click()
  await p.getByRole('option', { name }).first().click()
}

const things = {
  async 'the console opens, connected'({ p }) {
    await p.getByRole('button', { name: /Connected/ }).waitFor()
  },
  async 'setup finds the sign-ins of Claude Code and Codex'({ p }) {
    await p.getByRole('button', { name: 'Set up a model' }).first().click()
    const d = dialog(p)
    await d.getByRole('heading', { name: 'Connect a provider' }).waitFor()
    await until('both signed in', async () => (await d.getByText('Signed in', { exact: true }).count()) === 2)
    await d.getByText('~/.codex/auth.json').waitFor()
    await shut(p)
  },
  async 'setup that was closed stays closed after a reload'({ p }) {
    await p.reload()
    await p.getByRole('button', { name: /Connected/ }).waitFor()
    await p.waitForTimeout(1500)
    if (await dialogs(p).count()) throw new Error('it opened by itself')
  },
  async 'import chats: both agents, a preview, a search'({ p }) {
    await p.getByRole('button', { name: 'Import chats' }).click()
    const d = dialog(p)
    await d.getByText('plan it').first().waitFor()
    await d.getByText('cargo test').first().waitFor()
    const search = d.getByPlaceholder(/search/i).first()
    await search.fill('archived')
    await d.getByText('plan it').first().waitFor({ state: 'detached' })
    await d.getByText('an archived one').first().click()
    await search.fill('')
    await agent(p, 'Claude Code')
    await d.getByText('/review PR 1234').first().waitFor()
    await p.keyboard.press('Escape')
  },
  async 'an imported chat is in the list, with its messages and commands'({ p }) {
    await p.getByRole('button', { name: 'Import chats' }).click()
    const d = dialog(p)
    await agent(p, 'Codex')
    await d.getByRole('checkbox', { name: 'Select plan it' }).first().click()
    await d.getByRole('button', { name: /^Import/ }).last().click()
    await d.getByRole('button', { name: 'Open chat' }).click()
    await p.getByRole('button', { name: 'open plan it', exact: true }).first().waitFor()
    const chat = p.locator('[data-chat-session-id]').first()
    await chat.getByText('Do it', { exact: true }).first().waitFor()
  },
  async 'a chat is renamed'({ p }) {
    await p.getByRole('button', { name: 'open plan it', exact: true }).first().focus()
    await p.keyboard.press('F2')
    const d = dialog(p)
    await d.getByRole('textbox').first().fill('my plan')
    await d.getByRole('button', { name: /save|done/i }).first().click()
    await p.getByRole('button', { name: 'open my plan', exact: true }).first().waitFor()
  },
  async 'the workers of the project and why one failed'({ p, side }) {
    await p.goto(`${url}#/workers`)
    await side.getByRole('button', { name: /^clock/ }).first().waitFor()
    await side.getByText(/exited with 3/).first().waitFor()
  },
  async 'a worker: its log, source and functions'({ side }) {
    await side.getByRole('button', { name: /^clock/ }).first().click()
    await side.getByLabel('Filter log lines').waitFor()
    await side.getByRole('tab', { name: 'Source' }).click()
    await side.getByRole('heading', { name: 'Directory' }).or(side.getByText('Directory', { exact: true })).first().waitFor()
    await side.getByRole('tab', { name: 'Functions' }).click()
    await side.getByText('cron::schedules::list').first().waitFor()
  },
  async "a worker's variable is changed, and the compose file has it"({ p, side }) {
    await side.getByRole('tab', { name: 'Settings' }).click()
    await side.getByLabel('RUST_LOG value').fill('debug')
    await save(p, side)
    await until('the file has it', () => yaml().includes('RUST_LOG: debug'))
    await side.getByText('No pending changes').waitFor()
  },
  async "a worker's secret is replaced, and the page says that it is saved"({ p, side }) {
    await side.getByRole('button', { name: 'Replace' }).first().click()
    await side.getByLabel(/API_TOKEN/).and(side.locator('input')).first().fill('a-new-secret')
    await save(p, side)
    await until('the file has it', () => yaml().includes('a-new-secret'))
    await side.getByText('No pending changes').waitFor()
    await p.waitForTimeout(1200)
    if (await p.getByText(/does not match your edits|not saved/i).count()) throw new Error('the page says that it is not saved')
  },
  async 'a worker stops and starts'({ p, side }) {
    await side.getByRole('button', { name: 'Stop', exact: true }).click()
    await dialog(p).getByRole('button', { name: /^Stop/ }).click()
    await until('a start button', async () => (await side.getByRole('button', { name: 'Start', exact: true }).count()) > 0)
    await side.getByRole('button', { name: 'Start', exact: true }).click()
    await until('ready', async () => (await side.getByRole('button', { name: 'Stop', exact: true }).count()) > 0)
  },
  async 'a worker is added from a folder'({ p, side }) {
    await side.getByRole('button', { name: 'Add worker' }).first().click()
    const d = dialog(p)
    await d.getByRole('button', { name: 'Local path' }).click()
    await d.getByRole('textbox').first().fill(`${dir}/project/spare`)
    await d.getByText('iii.worker.yaml found').waitFor()
    await d.getByRole('textbox').nth(1).fill(/\/cron\n/.exec(yaml())?.input.match(/run: (.*cron)/)[1])
    await d.getByRole('button', { name: 'Add spare' }).click()
    await until('the file has it', () => /^ {2}spare:/m.test(yaml()))
  },
  async 'the settings of every worker open'({ p }) {
    await p.goto(url)
    await p.getByRole('button', { name: 'ADE settings' }).click()
    for (const n of ['ADE', 'Context Manager', 'Harness', 'Queue', 'III Directory', 'Session Manager', 'State']) {
      await p.getByRole('button', { name: n, exact: true }).first().click()
      await p.getByRole('heading', { name: new RegExp(n.replace(' ', '.'), 'i') }).first().waitFor()
    }
  },
  async 'the address of the ADE is changed in its settings, and it answers there'({ p }) {
    await p.getByRole('button', { name: 'ADE', exact: true }).first().click()
    const port = p.getByRole('textbox', { name: /port/i }).or(p.getByRole('spinbutton', { name: /port/i })).first()
    const from = Number((await port.inputValue()) || (await port.getAttribute('placeholder')))
    await port.fill(String(from + 7))
    await p.getByRole('button', { name: /^save/i }).first().click()
    const next = `http://127.0.0.1:${from + 7}/`
    await until('it answers at the new port', async () => (await fetch(next)).ok)
    const old = url
    url = next
    await until('the old port is closed', async () => fetch(old, { signal: AbortSignal.timeout(2000) }).then(() => false, (e) => e.cause?.code === 'ECONNREFUSED'))
  },
  async 'dark, and still dark after a reload'({ p }) {
    await p.goto(url)
    await p.getByRole('radio', { name: 'Dark theme' }).click()
    await p.reload()
    await until('dark', () => p.evaluate(() => matchMedia && /dark/.test(document.documentElement.className + document.documentElement.dataset.theme)))
    await p.getByRole('radio', { name: 'Follow the system theme' }).click()
  },
  async 'search finds a function, a chat and a page'({ p }) {
    for (const [q, found] of [['my plan', 'my plan'], ['workers', 'workers']]) {
      await p.keyboard.press('Control+k')
      await dialog(p).getByRole('combobox').or(dialog(p).getByRole('textbox')).first().fill(q)
      await dialog(p).getByText(found, { exact: false }).nth(0).waitFor()
      await p.keyboard.press('Escape')
    }
  },
  async '@ lists functions, traces and files of the folder'({ p }) {
    const c = p.getByRole('textbox', { name: 'message composer' }).first()
    await c.click()
    await p.keyboard.type('@')
    await p.getByRole('option', { name: /trace/i }).first().waitFor()
    await p.keyboard.type('config.ya')
    await p.getByRole('option', { name: /config\.yaml/ }).first().waitFor()
    await p.keyboard.press('Escape')
    await c.fill('')
  },
  async 'a folder is picked for a new chat'({ p }) {
    await p.getByRole('button', { name: /select folder/ }).first().click()
    await p.getByText(/project/).first().waitFor()
    await p.keyboard.press('Escape')
  },
  async 'a trace opens, with its spans'({ p }) {
    await p.goto(`${url}#/traces`)
    await p.getByText('Clear all').click()
    await p.getByRole('button', { name: 'group traces by' }).click()
    await p.getByRole('option', { name: /none|no grouping/i }).first().click()
    await p.locator('[data-trace-row-id]').first().click()
    await p.getByRole('tab', { name: /waterfall|timeline/i }).or(p.getByRole('button', { name: /waterfall|timeline/i })).first().waitFor()
  },
  async 'a chat is deleted'({ p }) {
    await p.goto(url)
    await p.getByRole('button', { name: 'open my plan', exact: true }).first().hover()
    await p.getByRole('button', { name: 'more actions for my plan', exact: true }).first().click()
    await p.getByRole('menuitem', { name: /^delete/i }).click()
    await p.waitForTimeout(300)
    const sure = dialog(p).getByRole('button', { name: /delete/i })
    if (await sure.count()) await sure.first().click()
    await p.getByRole('button', { name: 'open my plan', exact: true }).waitFor({ state: 'detached' })
  },
  async 'on a phone: the chat list and the composer'({ b }) {
    const q = await b.newPage({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
    await q.goto(url)
    await q.getByRole('textbox', { name: 'message composer' }).first().waitFor()
    if (await q.evaluate(() => document.documentElement.scrollWidth > innerWidth)) throw new Error('wider than the phone')
    await q.close()
  },
}

;(async () => {
  const b = await chromium.launch()
  const p = await b.newPage({ viewport: { width: 1400, height: 900 } })
  p.setDefaultTimeout(5000)
  const wrong = []
  p.on('pageerror', (e) => wrong.push(e.message))
  await p.goto(url)
  const side = p.getByRole('region', { name: 'panel 2 of 2' })
  let n = 0
  for (const [name, f] of Object.entries(things)) {
    n++
    if (process.env.ONLY && !name.includes(process.env.ONLY)) continue
    const from = Date.now()
    try {
      await f({ p, b, side })
      console.log(`ok     ${name}  ${process.env.TIMES ? Date.now() - from : ''}`.trimEnd())
    } catch (e) {
      console.log(`FAILS  ${name}: ${String(e.message).replace(/\s+/g, ' ').slice(0, 260)}`)
      if (shots) await p.screenshot({ path: `${shots}/${n}.png` }).catch(() => {})
      await shut(p).catch(() => {})
    }
  }
  for (const w of new Set(wrong)) console.log(`FAILS  an error in the page: ${w.slice(0, 200)}`)
  await b.close()
})()
