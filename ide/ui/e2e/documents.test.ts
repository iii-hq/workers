// @vitest-environment jsdom
/* The pane's reading against the real `document` worker on a real engine. It
   needs both programs (III_BIN, III_DOCUMENT_BIN) and is left out without
   them; CI has them and says so with III_E2E_REQUIRE. */
import { readFileSync } from 'node:fs'
import path from 'node:path'
import type { Host } from '@iii-dev/console-ui'
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import { type Engine, startEngine } from './engine'
import { problemOf, readDocument, readPictures } from '../src/page/document/read'

const { III_BIN, III_DOCUMENT_BIN, III_E2E_REQUIRE } = process.env
const FIXTURES = path.resolve(import.meta.dirname, '../../../document/tests/fixtures')
const file = (name: string) => new Blob([readFileSync(path.join(FIXTURES, name))])

let engine: Engine
const host = { iii: { call: (id: string, payload: Record<string, unknown>) => engine.call(id, payload) } } as unknown as Host

it.runIf(III_E2E_REQUIRE)('has the programs it needs', () => {
  expect([III_BIN, III_DOCUMENT_BIN].filter(Boolean)).toHaveLength(2)
})

describe.runIf(III_BIN && III_DOCUMENT_BIN)('with the real document worker', () => {
  beforeAll(async () => {
    engine = await startEngine(III_BIN ?? '')
    engine.start(III_DOCUMENT_BIN ?? '', ['--url', engine.url])
    // Two programs that start: there is no engine yet to hear events from.
    await vi.waitFor(() => engine.call('document::detect', { bytes_base64: 'YSxiCg==', file_name: 'a.csv' }), { timeout: 60_000, interval: 500 })
  }, 70_000)

  afterAll(() => engine?.stop())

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
