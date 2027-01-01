/** Catalogue 10, messages of the Chat: the declaration, what the VM makes of the calls, and what is shown when it can't. */
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { buildNativeUi } from '../src/build.mjs'
import { createTestHost, type TestHost } from '../src/testing/index.mjs'
import { fixture, opsSince, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const host = async (options = {}) => createTestHost({ bundle: await fixture('messages'), ...options })
const put = (key: string, size = 1) => ({ fn: 'demo::put', input: { key }, output: { size } })
const lines = (h: TestHost) => h.findAll({ type: 'Text' }).map((n) => h.prop(n.id, 'text'))

describe('what catalogue 10 adds to the schema', () => {
  it('types whose tags were free, and nothing in an older one', () => {
    expect(catalog.catalogVersion).toBeGreaterThanOrEqual(10)
    const tag = (name: string) => catalog.types.find((t: { name: string }) => t.name === name).tag
    const names = ['Band', 'Head', 'Places', 'Message', 'Crew']
    expect(names.map(tag)).toEqual([7, 8, 9, 43, 91])
    expect(catalog.features).not.toContain('message.v1')
  })

  it('names only rules of a message that are there', () => {
    const named = [...JSON.stringify(catalog).matchAll(/(?<!vectors\/)message\.([a-z]+)\b/g)].map(([, key]) => key)
    for (const key of named) expect(catalog.message, key).toHaveProperty(key)
  })
})

describe('the declaration of a message', () => {
  it('goes in ready: its functions, when it is drawn and the catalogue it needs', async () => {
    const h = await host()
    expect(h.ready.messages).toEqual([
      { id: 'file', of: ['demo::put', 'demo::finish'], when: 'done', catalog: 10, reads: ['demo::bytes'] },
      { id: 'job', of: ['demo::run'], when: 'started', catalog: 10, reads: ['demo::state'] },
    ])
    // The pages keep running on older apps, and using a Band warns nobody.
    expect(h.ready.catalog).toBe(1)
    await h.mountMessage('file', [put('a.png')])
    expect(h.logs.filter((l) => l.level === 'warn')).toEqual([])
  })

  it('stays out of ready when the app has none', async () => {
    const h = await createTestHost({ bundle: await fixture('tree') })
    expect('messages' in (h.ready as object)).toBe(false)
  })

  const MADE = `of: ['demo::put'], params: () => ({}), text: () => 'x', view: () => null`
  it.each([
    ['[{ id: "file" }]', 'message 0: is not a defineMessage(…) result'],
    [`[defineMessage({ id: 'File', ${MADE} })]`, 'message "File": the id must match [a-z][a-z0-9-]{0,31}'],
    [`[defineMessage({ id: 'a', ${MADE} }), defineMessage({ id: 'a', ${MADE} })]`, 'message "a": the id appears twice'],
    [
      `[defineMessage({ id: 'a', ${MADE} }), defineMessage({ id: 'b', ${MADE} })]`,
      'message "b": of: demo::put already has the message "a"',
    ],
    [`[defineMessage({ id: 'a', ${MADE}, of: [] })]`, 'message "a": of: 1 to 32 functions'],
    [`[defineMessage({ id: 'a', ${MADE}, of: ['put'] })]`, 'message "a": of: "put" is not a function id (<ns>::…)'],
    [
      `[defineMessage({ id: 'a', ${MADE}, of: ['other::put'] })]`,
      'message "a": of: must be functions of demo (demo::…), not other::put',
    ],
    [
      `[defineMessage({ id: 'a', ${MADE}, reads: ['other::get'] })]`,
      'message "a": reads: must be functions of demo (demo::…), not other::get',
    ],
    [`[defineMessage({ id: 'a', ${MADE}, when: 'soon' })]`, `message "a": when is 'done' or 'started', got "soon"`],
    [`[defineMessage({ id: 'a', ${MADE}, catalog: 9 })]`, 'message "a": catalog is a version from 10 to'],
    [`[defineMessage({ id: 'a', ${MADE}, text: undefined })]`, 'message "a": has no text'],
    [
      `Array.from({ length: 25 }, (_, i) => defineMessage({ id: 'm' + i, ${MADE} }))`,
      'defineApp: at most 24 messages, got 25',
    ],
  ])('is refused when it is wrong: %s', async (messages, error) => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-messages-'))
    try {
      const entry = join(dir, 'app.tsx')
      writeFileSync(
        entry,
        `import { defineApp, defineMessage, Page } from '@iii-dev/native-ui'
         void defineMessage
         defineApp({ pages: { root: () => <Page title="x" /> }, messages: ${messages} as never })`,
      )
      await expect(buildNativeUi({ entry, outfile: join(dir, 'native.js'), ns: 'demo' })).rejects.toThrow(error)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  it('needs the catalogue of the pages, or the one it says itself', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-messages-'))
    try {
      const entry = join(dir, 'app.tsx')
      const newest = catalog.catalogVersion
      writeFileSync(
        entry,
        `import { defineApp, defineMessage, Page } from '@iii-dev/native-ui'
         const made = (id: string) => ({ id, of: ['demo::' + id], params: () => ({}), text: () => 'x', view: () => null })
         defineApp({
           catalog: ${newest},
           pages: { root: () => <Page title="x" /> },
           messages: [defineMessage(made('a')), defineMessage({ ...made('b'), catalog: 10 })],
         })`,
      )
      const built = await buildNativeUi({ entry, outfile: join(dir, 'native.js'), ns: 'demo' })
      expect(built.messages.map((m) => m.catalog)).toEqual([newest, 10])
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  it('is written beside the bundle, and taken away with the last message', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-messages-'))
    const log = { info() {}, warn() {}, error() {} }
    try {
      const outfile = join(dir, 'native.js')
      const made = await buildNativeUi({ entry: join(pkg, 'test/fixtures/messages.tsx'), outfile, ns: 'demo', log })
      expect(made.messagesFile).toBe(join(dir, 'native.messages.json'))
      expect(JSON.parse(readFileSync(made.messagesFile as string, 'utf8'))).toEqual(made.messages)
      expect(made.messages.map((m) => m.id)).toEqual(['file', 'job'])
      const none = await buildNativeUi({ entry: join(pkg, 'test/fixtures/tree.tsx'), outfile, ns: 'demo', log })
      expect(none.messagesFile).toBeNull()
      expect(() => readFileSync(join(dir, 'native.messages.json'))).toThrow()
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  it('costs nothing to an app without messages', async () => {
    expect(await fixture('tree')).not.toContain('useMessage is only available')
    expect(await fixture('messages')).toContain('useMessage is only available')
  })
})

describe('a mounted message', () => {
  it('is a Message with its words, around what the view gives', async () => {
    const h = await host()
    const inst = await h.mountMessage('file', [put('a.png', 4)], { w: 300, session: 'c1' })
    const root = h.tree(inst)
    expect(root?.type).toBe('Message')
    expect(root?.props).toEqual({ text: 'Kept a.png', calls: 1 })
    expect(h.prop('file-a.png', 'text')).toBe('a.png 4 put 0')
    expect(h.prop('place', 'text')).toBe('message 300 c1')
    expect(h.messageShows(inst)).toEqual({ shows: 'view', text: 'Kept a.png', left: [] })
  })

  it('has one entry for each thing its calls said, in their order, and leaves out the ones that said nothing', async () => {
    const h = await host()
    const calls = [put('b.png'), put('a.png'), { fn: 'demo::finish', input: {} }, put('b.png'), put('b.png', 2)]
    const inst = await h.mountMessage('file', calls)
    expect(lines(h).slice(0, 3)).toEqual(['b.png 1 put 0', 'a.png 1 put 0', 'b.png 2 put 0'])
    expect(h.messageShows(inst)).toEqual({ shows: 'view', text: 'Kept 3 files', left: [2] })
    // The answer of that one came whole: it isn't left any more.
    await h.setMessageCalls(
      inst,
      calls.map((c, i) => (i === 2 ? put('c.png') : c)),
    )
    expect(h.messageShows(inst)).toEqual({ shows: 'view', text: 'Kept 4 files', left: [] })
  })

  it('counts the calls it is of, also one that draws nothing new, so that a host knows when its row may go', async () => {
    const h = await host()
    const calls = [put('a.png')]
    const inst = await h.mountMessage('file', calls)
    const counts = () => h.tree(inst)?.props?.calls
    expect(counts()).toBe(1)
    await h.setMessageCalls(inst, [...calls, put('a.png')])
    expect(counts()).toBe(2)
    await h.setMessageCalls(inst, [...calls, put('a.png'), { fn: 'demo::finish', input: {} }])
    expect([counts(), h.messageShows(inst).left]).toEqual([3, [2]])
  })

  it('goes on in place: a call more, another width', async () => {
    const h = await host()
    const inst = await h.mountMessage('file', [put('a.png')])
    await h.press('open')
    const from = h.messages.length
    await h.setMessageCalls(inst, [put('a.png'), put('b.png')])
    await h.resizeMessage(inst, 320)
    expect(h.prop('place', 'text')).toBe('message 320 s1')
    expect(h.messageShows(inst).text).toBe('Kept 2 files')
    // The same root, with what the person did in it.
    expect(opsSince(h, from).filter(([op]) => op === 7)).toEqual([])
    expect(lines(h)).toContain('opened')
    // What was drawn of the first file is still that: only the new one was made.
    expect(opsSince(h, from).filter(([op, , type]) => op === 1 && type === 10)).toHaveLength(1)
    // The same calls again say nothing.
    const quiet = h.messages.length
    await h.setMessageCalls(inst, [put('a.png'), put('b.png')])
    expect(h.messages.length).toBe(quiet)
  })

  it('is drawn from the first moment of a call only when it says started', async () => {
    const h = await host()
    const job = await h.mountMessage('job', [{ fn: 'demo::run', input: { name: 'Nightly' }, state: 'started' }])
    expect(h.messageShows(job)).toEqual({ shows: 'view', text: 'Nightly runs', left: [] })
    await h.setMessageCalls(job, [{ fn: 'demo::run', input: { name: 'Nightly' }, output: {} }])
    expect(h.messageShows(job).text).toBe('Nightly ran')
    const file = await h.mountMessage('file', [{ ...put('a.png'), state: 'started' }])
    expect(h.messageShows(file).shows).toBe('rows')
  })

  it('never gets the bytes of a file: a long string is cut', async () => {
    const h = await host()
    const max = catalog.limits.maxMessageValueChars
    await h.mountMessage('file', [{ fn: 'demo::put', input: { key: 'a.png', body: 'x'.repeat(100_000) } }])
    expect(h.prop('file-a.png', 'text')).toBe(`a.png ? put ${max}`)
  })

  it('plays a Video, which a widget only shows', async () => {
    const h = await host()
    await h.mountMessage('file', [put('a.mp4')])
    await h.time('video', 1)
  })

  it('unmounts, and lets go of its nodes', async () => {
    const h = await host()
    const inst = await h.mountMessage('file', [put('a.png')])
    await h.unmountMessage(inst)
    expect(h.findAll({ type: 'Message' })).toEqual([])
  })
})

describe('a message that cannot be drawn', () => {
  it('shows the rows when its calls said nothing, or params threw', async () => {
    const h = await host()
    const none = await h.mountMessage('file', [{ fn: 'demo::put', input: {} }])
    expect(h.messageShows(none)).toEqual({ shows: 'rows', text: null, left: [0] })
    const threw = await h.mountMessage('file', [put('boom')])
    expect(h.messageShows(threw)).toEqual({ shows: 'rows', text: null, left: [0] })
    expect(h.errors).toEqual([expect.objectContaining({ message: 'no such key' })])
    // Another call of the same answer still counts.
    await h.setMessageCalls(threw, [put('boom'), put('a.png')])
    expect(h.messageShows(threw)).toEqual({ shows: 'view', text: 'Kept a.png', left: [0] })
  })

  it('shows its words when the view threw, and the other surfaces go on', async () => {
    const h = await host()
    const good = await h.mountMessage('file', [put('a.png')])
    const bad = await h.mountMessage('file', [put('broken')])
    expect(h.messageShows(bad)).toEqual({ shows: 'text', text: 'Kept broken', left: [] })
    expect(h.errors).toEqual([expect.objectContaining({ message: 'a view that throws' })])
    expect(h.messageShows(good).shows).toBe('view')
    // Its calls changed: it is tried again.
    await h.setMessageCalls(bad, [put('b.png')])
    expect(h.messageShows(bad)).toEqual({ shows: 'view', text: 'Kept b.png', left: [] })
  })

  it('is drawn without words when text says none, and says so', async () => {
    const h = await host()
    const inst = await h.mountMessage('file', [put('mute')])
    expect(h.messageShows(inst)).toEqual({ shows: 'view', text: null, left: [] })
    expect(h.errors).toEqual([expect.objectContaining({ message: 'message "file": text must answer words' })])
  })
})

/** An app of these messages, whose views have `pieces`. */
async function built(messages: string, pieces: string): Promise<string> {
  const dir = mkdtempSync(join(tmpdir(), 'native-ui-messages-'))
  try {
    const [entry, outfile] = [join(dir, 'app.tsx'), join(dir, 'native.js')]
    writeFileSync(
      entry,
      `import { defineApp, defineMessage, Page, ${pieces} } from '@iii-dev/native-ui'
       void [${pieces}]
       defineApp({ catalog: 9, pages: { root: () => <Page title="x" /> }, messages: ${messages} as never })`,
    )
    await buildNativeUi({ entry, outfile, ns: 'demo', log: { info() {}, warn() {}, error() {} } })
    return readFileSync(outfile, 'utf8')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

describe('what a message may ask', () => {
  it('opens an address of its own worker after a touch without a question, and one of the web with it', async () => {
    const asked: unknown[] = []
    const h = await host({ ui: { openUrl: (args: unknown) => asked.push(args) > 0 } })
    await h.mountMessage('file', [put('a.png')])
    await h.press('open')
    expect([h.opened, asked.length]).toEqual([['iii://demo/a.png'], 0])
    await h.press('web')
    expect(h.opened).toEqual(['iii://demo/a.png', 'https://acme.test'])
    expect(asked).toHaveLength(1)
  })

  it('calls by itself only what it declares to read, and anything of its worker after a touch', async () => {
    const calls: string[] = []
    const kept = () => calls.push('keep')
    const h = await host({ calls: { 'demo::state': () => 'idle', 'demo::keep': kept } })
    await h.mountMessage('job', [{ fn: 'demo::run', input: { name: 'Nightly' }, state: 'started' }])
    expect(h.prop('job', 'text')).toBe('1 jobs idle')
    expect(calls).toEqual([])
    expect(h.errors.map((e) => e.message).join()).toMatch(
      /demo::keep: a message or a widget of the Context calls by itself only what its reads names/,
    )
    await h.mountMessage('file', [put('a.png')])
    await h.press('keep')
    expect(calls).toEqual(['keep'])
  })

  it('is not held to that beside a page of its worker: a request doesn’t say which of them asks', async () => {
    const calls: string[] = []
    const h = await host({ calls: { 'demo::state': () => 'idle', 'demo::keep': () => calls.push('keep') } })
    const page = await h.mount('root')
    const job = () => h.mountMessage('job', [{ fn: 'demo::run', input: { name: 'Nightly' }, state: 'started' }])
    await job()
    expect(calls).toEqual(['keep'])
    // The page closes, and nobody had pressed it: nothing more goes out.
    await h.unmount(page)
    await job()
    expect(calls).toEqual(['keep'])
  })

  it('what somebody wrote on the page is still saved as it closes', async () => {
    const calls: string[] = []
    const h = await host({ calls: { 'demo::state': () => 'idle', 'demo::keep': () => calls.push('keep') } })
    await h.mountMessage('file', [put('a.png')])
    const page = await h.mount('root')
    await h.type('note', 'Two mugs')
    await h.unmount(page)
    expect(calls).toEqual(['keep'])
    // Not what was written long before.
    const again = await h.mount('root')
    await h.type('note', 'Two mugs')
    await h.tick(5_001)
    await h.unmount(again)
    expect(calls).toEqual(['keep'])
  })

  it('copies only what somebody asked for', async () => {
    const h = await host()
    await h.mountMessage('file', [put('a.png')])
    await h.emitObserved('demo::on-copy', {})
    expect(h.clipboard).toEqual([])
    expect(h.errors.map((e) => e.message).join()).toMatch(/copies nothing by itself/)
    await h.press('copy')
    expect(h.clipboard).toEqual(['a.png'])
  })

  it('shows by itself only the files of what it declares to read', async () => {
    const h = await host({ calls: { 'demo::bytes': () => ({ data: 'AA==', size: 1, mime: 'video/mp4' }) } })
    await h.mountMessage('file', [put('a.mp4')])
    await expect(h.readFile('video')).resolves.toMatchObject({ size: 1 })
    const of = async (view: string, reads = '[]') => {
      const app = await built(
        `[defineMessage({ id: 'a', of: ['demo::put'], reads: ${reads}, params: () => ({}), text: () => 'x', view: () => ${view} })]`,
        'Compare, Image, Markdown, RemoteScreen, Video',
      )
      const h = await createTestHost({ bundle: app, strict: false })
      await h.mountMessage('a', [put('a.png')])
      return h
    }
    const cover = `{ fn: 'demo::cover' }`
    for (const view of [
      `<Image file={${cover}} />`,
      `<Video src={${cover}} label="It" />`,
      `<Compare before={${cover}} after={${cover}} />`,
      `<Markdown text="![a](a.png)" images={{ 'a.png': { file: ${cover} } }} />`,
    ]) {
      expect((await of(view)).violations.join(), view).toMatch(/shows a file of demo::cover: a message or a widget/)
      expect((await of(view, `['demo::cover']`)).violations, view).toEqual([])
    }
    // It waits for its play button.
    const poster = 'data:image/png;base64,iVBORw0KGgo='
    const waits = await of(`<Video src={${cover}} label="It" poster="${poster}" />`)
    expect(waits.violations).toEqual([])
    await expect(waits.readFile({ type: 'Video' })).rejects.toThrow(/any other waits for a touch/)
    const live = await of(`<RemoteScreen session="s" wire={{}} />`, `['demo::cover']`)
    expect(live.violations.join()).toMatch(/RemoteScreen \d+ is in the message "a": it is in none/)
  })

  it('has the files of the message somebody touched, and not those of the one beside it', async () => {
    const poster = 'data:image/png;base64,iVBORw0KGgo='
    const view = `() => {
      const [{ key }] = useMessage().items()
      return <Column>
        <Button testTag={'press-' + key} title="Press" onPress={() => {}} />
        <Video testTag={'video-' + key} src={{ fn: 'demo::cover' }} label="It" poster="${poster}" />
      </Column>
    }`
    const bundle = await built(
      `[defineMessage({ id: 'a', of: ['demo::put'], params: (c) => c.input, text: () => 'x', view: ${view} })]`,
      'Button, Column, useMessage, Video',
    )
    const h = await createTestHost({
      bundle,
      calls: { 'demo::cover': () => ({ data: 'AA==', size: 1, mime: 'video/mp4' }) },
    })
    await h.mountMessage('a', [put('one')])
    await h.mountMessage('a', [put('two')])
    await h.press('press-one')
    await expect(h.readFile('video-one')).resolves.toMatchObject({ size: 1 })
    await expect(h.readFile('video-two')).rejects.toThrow(/any other waits for a touch/)
  })

  it('opens no address of its own long after the touch, nor in an app that knows of none', async () => {
    const late = await host()
    await late.mountMessage('file', [put('a.png')])
    await late.emitObserved('demo::on-open', {})
    expect(late.opened).toEqual([])
    expect(late.errors.map((e) => e.message).join()).toMatch(/nobody pressed/)
    const old = await host({ catalog: 9 })
    await old.mountWidget('place')
    await old.emitObserved('demo::on-open', {})
    expect(old.opened).toEqual([])
  })
})

describe('message.json', () => {
  const { descriptors, folds, shell, heights, lines, crews, rules } = JSON.parse(
    readFileSync(join(pkg, 'vectors/message.json'), 'utf8'),
  )

  it('never has a second one beside a built-in that asks for a newer app, nor loses its messages for it', () => {
    for (const { name, builtIn, draws, descriptor: d, has } of descriptors) {
      const beside = d.v === 2 && builtIn.includes(d.replaces) && d.catalog > draws
      if (beside || d.v > 2) expect(has, name).not.toBe('all')
      if (beside) expect(has, name).toBe(d.messages ? 'messages' : 'nothing')
    }
    expect(new Set(descriptors.map((c: { has: string }) => c.has))).toEqual(new Set(['all', 'messages', 'nothing']))
  })

  it('takes a command for a call only when it begins with iii, and names another engine in none', () => {
    type Case = { engine: { port: number; namespace: string } | null; command: string; call: { fn: string } | null }
    expect(new Set(shell.map((c: Case) => JSON.stringify([c.engine, c.command]))).size).toBe(shell.length)
    for (const { engine, command, call } of shell as Case[]) {
      if (!call) continue
      expect(command).toMatch(/^(\/\S+\/)?(iii|(sh|bash|zsh) -l?c ['"]iii) /)
      expect(command).toContain(`call ${call.fn}`)
      for (const [, port] of command.matchAll(/(?:--port[= ]|:)(\d{5})\b/g))
        expect(Number(port), command).toBe(engine?.port)
      for (const [, name] of command.matchAll(/(?:--namespace[= ]| -n ?)(\w+)/g))
        expect(name, command).toBe(engine?.namespace)
    }
    for (const way of ['--engine', '--address', '--port', '--namespace', '-n ', 'III_URL']) {
      expect(
        shell.some((c: Case) => !c.call && c.command.includes(way)),
        way,
      ).toBe(true)
    }
  })

  it('has one line of Unicode characters where it says a line, whatever ends the other one', () => {
    for (const { name, text, is } of lines as { name: string; text: string; is: boolean }[]) {
      const said = text.trim()
      expect(said !== '' && [...said].length <= catalog.limits.maxContextLineChars && !said.includes('\n'), name).toBe(
        is,
      )
    }
    expect(lines.some((c: { text: string; is: boolean }) => !c.is && c.text.includes('\r\n'))).toBe(true)
  })

  it('lets nothing out of a message that neither its declaration names nor a press asked for', () => {
    type Step = {
      at: number
      press?: number
      beside?: number
      message?: number | null
      id?: string
      place?: 'context'
      may?: string
      fn?: string
      is?: boolean
    }
    type Declared = { id: string; reads?: string[] }
    for (const { name, declarations, widgets, steps } of rules) {
      const named = [...declarations, ...widgets].flatMap((d: Declared) => d.reads ?? [])
      /** What each that is drawn declares itself: a widget of the Context may have the id of a message. */
      const own = new Map<number, string[]>()
      let beside = 0
      steps.forEach((s: Step, i: number) => {
        beside = s.beside ?? beside
        if (s.id && s.message) {
          const list: Declared[] = s.place === 'context' ? widgets : declarations
          own.set(s.message, list.find((d) => d.id === s.id)?.reads ?? [])
        }
        const pressed = steps.slice(0, i).some((p: Step) => p.press !== undefined && s.at - p.at <= 10_000)
        if (s.may === 'stream') expect(s.is, name).toBe(!s.message)
        if (!s.is || !s.message || pressed) return
        expect(s.may === 'read' ? own.get(s.message) : named, name).toContain(s.fn)
      })
    }
    const said = rules.flatMap((r: { steps: Step[] }) => r.steps.filter((s) => s.may))
    for (const may of ['read', 'call', 'copy', 'stream']) {
      const is = said.filter((s: Step) => s.may === may).map((s: Step) => s.is)
      expect(new Set(is), may).toEqual(new Set([true, false]))
    }
  })

  it('has every call in one message at most, in order, and each message where its first call is', () => {
    expect(folds.length).toBeGreaterThanOrEqual(10)
    for (const { name, calls, messages } of folds) {
      const all = messages.flatMap((m: { calls: number[] }) => m.calls)
      expect(new Set(all).size, name).toBe(all.length)
      for (const m of messages) {
        expect(m.at, name).toBe(m.calls[0])
        expect(m.calls, name).toEqual([...m.calls].sort((a: number, b: number) => a - b))
        expect(m.calls.length, name).toBeLessThanOrEqual(catalog.limits.maxMessageCalls)
        for (const i of m.calls) expect(calls[i].state, name).not.toBe('failed')
      }
    }
  })

  it('stands every i of a crew inside its width, none on another, each on the same ground', () => {
    for (const { name, count, width, words, is } of crews) {
      expect(is.all.length, name).toBe(Math.min(count, catalog.limits.maxCrew))
      is.all.forEach(([x, h]: [number, number], i: number) => {
        const next = is.all[i + 1]?.[0] ?? width + 0.01
        // Thinner than 4 dp they would be lines: more than fit stand closer than their share.
        if (is.u > 4) expect(x + is.u, `${name}, ${i}`).toBeLessThanOrEqual(next)
        expect(h + 1.5 * is.u, `${name}, ${i}`).toBeLessThanOrEqual(is.height + 0.01)
      })
      if (words && count) expect(is.all[0][0], name).toBe(0)
    }
  })

  it('never has a height over the most, one while it is held, or two in a second for the same calls', () => {
    for (const h of heights) {
      expect(h.is.height, h.name).toBeLessThanOrEqual(h.most)
      const early = h.now - h.since < 1000 && !h.told
      if (h.height !== null && (h.held || early)) expect(h.is.height, h.name).toBe(h.height)
      if (h.is.again !== null) expect(h.is.again, h.name).toBeGreaterThan(h.now)
    }
  })
})

describe('useSurface', () => {
  it('says a widget is on the Dashboard, with the width of its body', async () => {
    const h = await host()
    await h.mountWidget('place', {}, { size: 'M', w: 358, h: 120 })
    expect(h.prop('place', 'text')).toBe('dashboard 358 none')
  })
})

describe('the pieces of a message', () => {
  const put = { fn: 'demo::move', input: {}, output: { key: 'ACME-23', title: 'Gift cards', status: 'todo' } }
  const pieces = async () => {
    const h = await createTestHost({
      bundle: await fixture('../../conformance/apps/catalog10-pieces'),
      calls: { 'demo::move': () => ({}) },
    })
    await h.mountMessage('ticket', [put])
    return h
  }

  it('Places sends only another place, and stays where it is until the app moves it', async () => {
    const h = await pieces()
    await expect(h.select('places', 0)).rejects.toThrow('is no other place')
    await expect(h.select('places', 3)).rejects.toThrow('is no other place')
    expect(h.prop('places', 'at')).toBe(0)
    await h.select('places', 1)
    expect(h.prop('places', 'at')).toBe(1)
  })

  it('a Head has no title of its own unless one is given', async () => {
    const h = await pieces()
    expect(h.prop('head', 'title') ?? null).toBeNull()
    expect(h.prop('head', 'code')).toBe('ACME-23')
  })
})
