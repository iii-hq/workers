// @vitest-environment jsdom
/* The pane's reading against the real `document` worker on a real engine. It
   needs both programs (III_BIN, III_DOCUMENT_BIN) and is left out without
   them; CI has them and says so with III_E2E_REQUIRE. */
import { type ChildProcess, execFile, spawn } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'
import type { Host } from '@iii-dev/console-ui'
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import { problemOf, readDocument, readPictures } from '../src/page/document/read'

const { III_BIN, III_DOCUMENT_BIN, III_E2E_REQUIRE } = process.env
const FIXTURES = path.resolve(import.meta.dirname, '../../../document/tests/fixtures')
const file = (name: string) => new Blob([readFileSync(path.join(FIXTURES, name))])

const run = promisify(execFile)
const started: ChildProcess[] = []
let folder = ''
let url = ''

/** The call as the page makes it, by the command line. */
const call = async (id: string, payload: Record<string, unknown>) => {
  try {
    const { stdout } = await run(III_BIN ?? '', ['call', '--no-follow', '--engine', url, id, '--json', JSON.stringify(payload)], { cwd: folder, maxBuffer: 1 << 26 })
    return JSON.parse(stdout)
  } catch (error) {
    throw new Error(String((error as { stderr?: string }).stderr || error))
  }
}
const host = { iii: { call } } as unknown as Host

function start(program: string, args: string[]) {
  const child = spawn(program, args, {
    cwd: folder,
    stdio: 'ignore',
    env: { ...process.env, HOME: folder, III_URL: url, III_ENGINE_WS_URL: url },
  })
  started.push(child)
}

const freePort = () =>
  new Promise<number>((resolve) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const address = server.address()
      server.close(() => resolve(typeof address === 'object' && address !== null ? address.port : 0))
    })
  })

it.runIf(III_E2E_REQUIRE)('has the programs it needs', () => {
  expect([III_BIN, III_DOCUMENT_BIN]).toEqual([expect.any(String), expect.any(String)])
})

describe.runIf(III_BIN && III_DOCUMENT_BIN)('with the real document worker', () => {
  beforeAll(async () => {
    folder = mkdtempSync(path.join(tmpdir(), 'ide-documents-'))
    const port = await freePort()
    url = `ws://127.0.0.1:${port}`
    const config = path.join(folder, 'config.yaml')
    writeFileSync(config, `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${port} }\n`)
    start(III_BIN ?? '', ['--no-update-check', '-c', config])
    start(III_DOCUMENT_BIN ?? '', ['--url', url])
    // Two programs that start: there is no engine yet to hear events from.
    await vi.waitFor(() => call('document::detect', { bytes_base64: 'YSxiCg==', file_name: 'a.csv' }), { timeout: 60_000, interval: 500 })
  }, 70_000)

  afterAll(() => {
    for (const child of started.reverse()) child.kill()
    rmSync(folder, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  })

  it.each([
    ['sample.docx', ['Quarterly Notes', '| Metric | Value |', '| --- | --- |', '| Requests | 21480 |']],
    ['sample.xlsx', ['| scenario | jobs per second |', '| fanout | 2184 |']],
    ['sample.pptx', ['Three Primitives', 'Worker, function, observer.']],
    ['sample.rtf', ['Release notes', 'The queue drained in 40 ms.']],
    ['sample.odt', ['# Orchard plan', 'Two rows of plums.']],
    ['sample.epub', ['# First chapter', 'It rained on the beans.']],
  ])('reads the text of %s', async (name, lines) => {
    const { body, cut, notes } = await readDocument(host, file(name), name)
    for (const line of lines) expect(body).toContain(line)
    expect([cut, notes]).toEqual([false, ''])
  })

  it('keeps a heading, takes the notes out of the text and the break out of a cell', async () => {
    const { body, notes, notesMissing } = await readDocument(host, file('notes.docx'), 'notes.docx')
    expect(body).toMatch(/^# Pears$/m)
    expect(body).toMatch(/Pears ripen off the tree\. ?\\\[(\d+)\\\]/)
    expect(notes).toMatch(/^\\\[\d+\\\] In a cool room\.$/)
    expect(notesMissing).toBe(false)
    expect(body).toMatch(/\| Pear \| early +late \|/)
  })

  it('gets the picture of a slide', async () => {
    const { sources, total } = await readPictures(host, file('sample.pptx'), 'sample.pptx')
    expect(total).toBe(1)
    expect(sources).toEqual([expect.stringMatching(/^data:image\/png;base64,iVBOR/)])
  })

  it('knows a damaged file and one it cannot read from what the worker says', async () => {
    const problem = (blob: Blob, name: string) =>
      readDocument(host, blob, name).then(
        () => 'none',
        (error) => problemOf(error).problem,
      )
    expect(await problem(file('sample.docx').slice(0, 300), 'a.docx')).toBe('broken')
    expect(await problem(new Blob(['nothing much']), 'a.xyz')).toBe('unknown')
  })
})
