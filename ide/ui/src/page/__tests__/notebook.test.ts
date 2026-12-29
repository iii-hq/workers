// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { CELLS, jsonText, type NotebookOutput, readNotebook, streamText, TEXT_CHARS } from '../notebook'
import { frameHeight, htmlCost, savedFrame } from '../saved-html'
import { codeCost, VIEW_COST } from '../view-cost'

const file = (cells: unknown[], extra: object = {}) =>
  JSON.stringify({ nbformat: 4, nbformat_minor: 5, metadata: { language_info: { name: 'python' } }, cells, ...extra })

function outputs(...raw: unknown[]): NotebookOutput[] {
  const read = readNotebook(file([{ cell_type: 'code', source: 'x', execution_count: 1, outputs: raw }]))
  if (read.kind !== 'notebook') throw new Error(read.kind)
  return read.notebook.cells[0].outputs
}
/** The page a browser gets, or nothing when the source shows instead. */
const pageOf = (html: string) => savedFrame(html)?.page ?? ''
const tree = (page: string) => new DOMParser().parseFromString(page, 'text/html')
const shown = (data: object) => outputs({ output_type: 'display_data', data, metadata: {} })[0]

describe('readNotebook', () => {
  it('reads cells in order, with text given whole or in lines', () => {
    const read = readNotebook(
      file([
        { cell_type: 'markdown', source: ['# Title\n', 'text'] },
        { cell_type: 'code', source: 'print(1)', execution_count: 7, outputs: [] },
        { cell_type: 'raw', source: 'as is' },
      ]),
    )
    expect(read).toMatchObject({
      kind: 'notebook',
      notebook: {
        language: 'python',
        count: 3,
        cells: [
          { kind: 'markdown', source: '# Title\ntext', run: null, outputs: [], moreOutputs: 0, attachments: {} },
          { kind: 'code', source: 'print(1)', run: 7, outputs: [], moreOutputs: 0 },
          { kind: 'raw', source: 'as is', run: null, outputs: [], moreOutputs: 0 },
        ],
      },
    })
  })

  it('tells what is wrong with a file it cannot read', () => {
    expect(readNotebook('').kind).toBe('empty')
    expect(readNotebook(file([])).kind).toBe('empty')
    expect(readNotebook('{"cells": [{"cell_type"').kind).toBe('broken')
    expect(readNotebook('[1, 2]').kind).toBe('broken')
    expect(readNotebook(`\ufeff${file([{ source: 'x' }])}`).kind).toBe('notebook')
    expect(readNotebook('{"nbformat": 3, "worksheets": []}').kind).toBe('old')
  })

  it('survives cells and outputs of the wrong shape', () => {
    const read = readNotebook(file([null, 4, { cell_type: 'code', source: { a: 1 }, outputs: 'no' }, { outputs: [null, {}] }]))
    expect(read.kind).toBe('notebook')
  })

  it('keeps the pictures pasted into a Markdown cell, and nothing else that calls itself one', () => {
    const read = readNotebook(
      file([{ cell_type: 'markdown', source: '![a](attachment:a.png)', attachments: { 'a.png': { 'image/png': 'AAAA' }, b: { 'image/png': 'https://example.com' }, c: 1 } }]),
    )
    expect(read.kind === 'notebook' && read.notebook.cells[0].attachments).toEqual({ 'a.png': 'data:image/png;base64,AAAA' })
  })
})

describe('outputs', () => {
  it('says which forms it cannot show', () => {
    const name = { 'text/plain': 'IntSlider(value=0)' }
    for (const type of ['application/javascript', 'application/vnd.jupyter.widget-view+json', 'application/pdf']) {
      expect(shown({ ...name, [type]: 'x' })).toMatchObject({ kind: 'text', text: name['text/plain'], note: expect.stringContaining(`cannot be shown here (${type})`) })
      expect(shown({ 'image/png': 'AAAA', [type]: 'x' })).toMatchObject({ kind: 'image', note: expect.stringContaining(type) })
    }
  })

  it('shows what follows a terminal that erased its lines very often', () => {
    const erased = (name: string) => ({ output_type: 'stream', name, text: '\u001b[2K'.repeat(20_000) })
    const result = { output_type: 'execute_result', data: { 'text/plain': 'done' } }
    const read = readNotebook(JSON.stringify({ nbformat: 4, cells: [{ cell_type: 'code', source: '', outputs: [erased('stdout'), erased('stderr'), result] }] }))
    const cell = read.kind === 'notebook' ? read.notebook.cells[0] : null
    expect(cell?.outputs.at(-1)).toMatchObject({ kind: 'text', text: 'done' })
    expect(cell?.moreOutputs).toBe(0)
    expect(cell?.cost).toBeLessThanOrEqual(VIEW_COST)
  })

  it('counts a line for any line ending', () => {
    for (const end of ['\n', '\r', '\r\n']) expect(codeCost(end.repeat(10))).toBe(2 + 10 * end.length + 22)
  })

  it('lets a drawing wait that is too large, or too much for its cell, and loses none', () => {
    const drawing = (parts: string) => ({ output_type: 'display_data', data: { 'image/svg+xml': `<svg>${parts}</svg>` } })
    expect(outputs(drawing('<path/>'.repeat(200)))[0]).not.toHaveProperty('waits')
    expect(outputs(drawing('<path/>'.repeat(20_001)))[0]).toMatchObject({ kind: 'image', waits: true })
    // Each is fine by itself, and used parts count: 139 elements, 140 times.
    const copied = `<g id="a">${'<g/>'.repeat(138)}</g>${'<use href="#a"/>'.repeat(140)}`
    const plots = outputs(...Array(50).fill(drawing(copied)))
    expect(plots).toHaveLength(50)
    expect(plots.map((plot) => 'waits' in plot)).toEqual([false, ...Array(49).fill(true)])
    // An ordinary cell of three plots.
    const points = `<path id="p" d="${'M 0 1 '.repeat(40)}"/>${'<use href="#p"/>'.repeat(3000)}`
    expect(outputs(...Array(3).fill(drawing(points))).some((plot) => 'waits' in plot)).toBe(false)
    const pages = outputs(...Array(3).fill({ output_type: 'display_data', data: { 'text/html': `<svg>${copied}</svg>` } }))
    expect(pages.map((page) => 'waits' in page)).toEqual([false, true, true])
  })

  it('joins the pieces of one stream, and keeps errors apart', () => {
    expect(
      outputs(
        { output_type: 'stream', name: 'stdout', text: ['a\n'] },
        { output_type: 'stream', name: 'stdout', text: 'b\n' },
        { output_type: 'stream', name: 'stderr', text: 'careful\n' },
      ),
    ).toEqual([
      { kind: 'text', text: 'a\nb\n', stream: 'stdout' },
      { kind: 'text', text: 'careful\n', stream: 'stderr' },
    ])
  })

  it('leaves the last state of a progress bar', () => {
    expect(streamText('10%\r50%\r100%\ndone\r\n')).toBe('100%\ndone\n')
    expect(streamText('a\rb\r\r\nc\r\r\n\r\n')).toBe('b\nc\n\n')
  })

  it('shows an error by its traceback, or by its name', () => {
    expect(outputs({ output_type: 'error', ename: 'E', evalue: 'v', traceback: ['one', 'two'] })).toEqual([
      { kind: 'text', text: 'one\ntwo', stream: 'error' },
    ])
    expect(outputs({ output_type: 'error', ename: 'E', evalue: 'v', traceback: [] })[0]).toMatchObject({ text: 'E: v' })
  })

  it('prefers a picture, then HTML, then Markdown, then text', () => {
    const all = { 'image/png': 'iVBO\nRw0=', 'text/html': '<b>x</b>', 'text/markdown': '*x*', 'text/plain': 'x' }
    expect(shown(all)).toMatchObject({ kind: 'image', src: 'data:image/png;base64,iVBORw0=' })
    expect(shown({ ...all, 'image/png': undefined })).toMatchObject({ kind: 'html', frame: expect.objectContaining({ page: expect.stringContaining('<b>x</b>') }) })
    expect(shown({ 'text/markdown': '*x*', 'text/plain': 'x' })).toEqual({ kind: 'markdown', text: '*x*' })
    expect(shown({ 'text/plain': ['x', 'y'] })).toEqual({ kind: 'text', text: 'xy', stream: 'result' })
    expect(shown({ 'image/svg+xml': '<svg/>' })).toMatchObject({ kind: 'image', src: 'data:image/svg+xml;charset=utf-8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%2F%3E' })
  })

  it('draws an SVG with half a character in it', () => {
    expect(shown({ 'image/svg+xml': '<svg>\ud800</svg>' })).toMatchObject({ kind: 'image' })
  })

  it('does not take something else for a picture', () => {
    expect(shown({ 'image/png': 'https://example.com/x.png', 'text/plain': 'x' })).toMatchObject({ kind: 'text', text: 'x' })
  })

  it('says so when an output needs its script, also when something of it shows', () => {
    const script = expect.stringMatching(/^Scripts, sound, video, other pages and anything from the web .* left out of this output\.$/)
    const cases: [string, object][] = [
      ['<div id="p"></div><script>draw("p")</script><style>b{}</style>', { kind: 'text', text: 'words', note: script }],
      ['<title>Plot</title><div id=x></div><script>x()</script>', { kind: 'text', note: script }],
      ['<img id="frame"><script>x()</script>', { kind: 'text', note: script }],
      ['<span>Loading ...</span><script>x()</script>', { kind: 'html', note: script }],
      ['<iframe src="https://example.com/v"></iframe>', { kind: 'text', note: script }],
      ['<b>x</b><img src=a.png>', { kind: 'html', note: script }],
      ['<div></div>', { kind: 'text', note: 'This output is empty.' }],
      ['<b>x</b><img/src=a.png>', { kind: 'html', note: script }],
      ['<img alt="a>b" src=https://example.com/a.png>', { kind: 'html', note: script }],
      ['<svg><image href="a.png"/></svg>', { kind: 'html', note: script }],
      ['<b style="background:url(a.png)">x</b>', { kind: 'html', note: script }],
      ['<b>x</b><input type=image src=a>', { kind: 'html', note: expect.stringMatching(/^Scripts, sound.* Its buttons and fields do nothing here\.$/) }],
      ['<button onclick="go()">Copy</button>', { kind: 'html', note: 'Its buttons and fields do nothing here.' }],
      ['<b>x</b><img srcset="https://example.com/a.png">', { kind: 'html', note: script }],
      ['<b>x</b><picture><source srcset="a.png"></picture>', { kind: 'html', note: script }],
    ]
    for (const [html, output] of cases) expect(shown({ 'text/html': html, 'text/plain': 'words' })).toMatchObject(output)
    expect(shown({ 'text/html': '<p style="background:url(data:image/png;base64,AAAA)">x</p>' })).toEqual({ kind: 'html', cost: expect.any(Number), frame: expect.objectContaining({ copies: 0 }) })
    expect(shown({ 'application/vnd.plotly.v1+json': {} })).toMatchObject({ text: '', note: expect.stringContaining('(application/vnd.plotly') })
    expect(outputs({ output_type: 'display_data', data: {} })).toEqual([])
  })

  it('shows what an object holds, not its name', () => {
    const name = { 'text/plain': '<IPython.core.display.Math object>' }
    expect(shown({ ...name, 'text/latex': '$x^2$' })).toMatchObject({ text: '$x^2$' })
    expect(shown({ ...name, 'application/json': { a: 1 } })).toMatchObject({ text: '{\n  "a": 1\n}' })
    expect(shown({ ...name, 'text/markdown': 'x'.repeat(TEXT_CHARS + 1) })).toMatchObject({ text: 'x'.repeat(TEXT_CHARS) })
    expect(shown({ 'text/plain': 'x**2', 'text/latex': '$x^2$' })).toMatchObject({ text: 'x**2' })
    expect(shown(name)).toMatchObject({ text: name['text/plain'] })
  })

  it('stops at its limits and says so', () => {
    expect(shown({ 'text/plain': 'x'.repeat(TEXT_CHARS + 5) })).toMatchObject({ text: 'x'.repeat(TEXT_CHARS), note: expect.stringContaining('This output is long') })
    const read = readNotebook(file([{ cell_type: 'code', source: '', outputs: Array(130).fill({ output_type: 'display_data', data: { 'text/plain': 'x' } }) }]))
    expect(read.kind === 'notebook' && [read.notebook.cells[0].outputs.length, read.notebook.cells[0].moreOutputs]).toEqual([50, 80])
  })
})

it('opens a notebook with a picture of ten million characters', () => {
  const picture = `![a](data:image/png;base64,${'A'.repeat(10_000_000)})`
  const read = readNotebook(file([{ cell_type: 'markdown', source: `${picture} and **more**` }, { cell_type: 'raw', source: 'next' }]))
  expect(read.kind === 'notebook' && read.notebook.cells.map((cell) => [cell.kind, cell.plain])).toEqual([
    ['markdown', false],
    ['raw', false],
  ])
  expect(shown({ 'text/markdown': picture })).toMatchObject({ kind: 'markdown' })
  expect(shown({ 'image/png': 'A'.repeat(10_000_000) })).toMatchObject({ kind: 'image' })
}, 30_000)

it('keeps a file of many cells or much HTML within limits', () => {
  const read = readNotebook(file(Array(CELLS + 5).fill({ cell_type: 'raw', source: 'x' })))
  expect(read.kind === 'notebook' && [read.notebook.cells.length, read.notebook.count]).toEqual([CELLS, CELLS + 5])
  const row = '<tr><td>1</td></tr>'
  expect(shown({ 'text/html': row.repeat(VIEW_COST) })).toMatchObject({ kind: 'text', note: expect.stringContaining('too large') })
  expect(shown({ 'text/html': `<img src="data:image/png;base64,${'A'.repeat(1_000_000)}">` })).toMatchObject({ kind: 'html' })
})

it('prints JSON no further than it is shown', () => {
  expect(jsonText({ a: [1, 'x', null], b: {}, c: [] })).toBe(JSON.stringify({ a: [1, 'x', null], b: {}, c: [] }, null, 2))
  let deep: unknown = 1
  for (let level = 0; level < 3000; level++) deep = [deep]
  expect(jsonText(deep).length).toBeLessThan(2000)
  expect(jsonText(Array(1_000_000).fill('word')).length).toBeLessThan(TEXT_CHARS + 100)
  const bomb = `{"output_type":"display_data","data":{"application/json":${'['.repeat(3000)}${']'.repeat(3000)}}}`
  const start = performance.now()
  const read = readNotebook(`{"nbformat":4,"cells":[{"cell_type":"code","source":"","outputs":[${Array(140).fill(bomb).join(',')}]}]}`)
  expect(read.kind === 'notebook' && read.notebook.cells[0]).toMatchObject({ moreOutputs: 90 })
  expect(performance.now() - start).toBeLessThan(2000)
})

it('stops reading outputs once enough are shown', () => {
  const read = readNotebook(file([{ cell_type: 'code', source: '', outputs: Array(300_000).fill({}) }]))
  expect(read.kind === 'notebook' && read.notebook.cells[0]).toMatchObject({ outputs: [], moreOutputs: 295_000 })
})

it('reads hostile text and HTML in a moment', () => {
  const start = performance.now()
  streamText(`${'\r'.repeat(1_000_000)}x`)
  streamText('\r'.repeat(1_000_000))
  streamText('\r\n'.repeat(500_000))
  for (const piece of ['<', '<script', '</script ', '<a ', '<img ', '<img src ', '<audio ', '<audio>', '<pre>', '<pre', '\n', '<math href', 'href= ', 'a ', '</div ', '<source ', ' ', '<td colspan=', '<td colspan= ', 'colspan', '</p>', '<use ', '<i>']) {
    const html = `<b>x</b><td colspan=${piece.repeat(900_000 / piece.length)}`
    shown({ 'text/html': html })
    pageOf(html)
    frameHeight(html)
  }
  expect(performance.now() - start).toBeLessThan(10_000)
}, 30_000)

it('sizes the frame of saved HTML', () => {
  expect(frameHeight('<b>x</b>')).toBe(56)
  expect(frameHeight('<tr></tr>'.repeat(4))).toBe(142)
  expect(frameHeight('<tr></tr>'.repeat(400))).toBe(480)
  expect(frameHeight(`<pre>${'line\n'.repeat(10)}</pre>`)).toBe(226)
  for (const line of ['<div>line</div>', '<div><b>line</b></div>', '<dt>line</dt>', '<dd>line', 'line<br>', '<p>line']) {
    expect(frameHeight(line.repeat(10))).toBeGreaterThanOrEqual(26 + 9 * 24)
  }
  expect(frameHeight('<div><div></div></div>'.repeat(10))).toBe(56)
  expect(frameHeight(`<b>x</b>${'\n'.repeat(50)}`)).toBe(56)
  expect(frameHeight('<img src="data:image/png;base64,AAAA">')).toBe(420)
})

describe('one budget for what a cell draws', () => {
  const cellOf = (cell: object) => {
    const read = readNotebook(file([cell]))
    if (read.kind !== 'notebook') throw new Error(read.kind)
    return read.notebook.cells[0]
  }
  const table = `${'|a'.repeat(99)}\n${'|-'.repeat(99)}\n${'|\n'.repeat(49)}`
  const worst = '['.repeat(5000) + ']'.repeat(5000)
  const display = (data: object) => ({ output_type: 'display_data', data })

  it('is never more than a view, whatever takes the room, and says what is left out', () => {
    const cases: object[] = [
      { cell_type: 'code', source: '\n'.repeat(4999), outputs: Array(50).fill(display({ 'text/markdown': table })) },
      { cell_type: 'code', source: '', outputs: Array(50).fill(display({ 'text/markdown': worst })) },
      { cell_type: 'code', source: '', outputs: Array(50).fill(display({ 'text/plain': 'x'.repeat(100_000) })) },
      { cell_type: 'code', source: '', outputs: Array(50).fill(display({ 'text/html': '<i>x</i>'.repeat(2000) })) },
      { cell_type: 'code', source: '', outputs: Array(50).fill(display({ 'text/plain': '\u001b[1ma'.repeat(5000) })) },
    ]
    for (const cell of cases) {
      const { cost, outputs, moreOutputs, plain } = cellOf(cell)
      expect(cost).toBeLessThanOrEqual(VIEW_COST)
      expect(plain || moreOutputs > 0 || outputs.some((output) => output.kind === 'text' && output.note)).toBeTruthy()
    }
  })

  it('leaves an ordinary cell as it is', () => {
    const source = Array(20).fill('A paragraph with *some* words and a [link](https://example.com).').join('\n\n')
    expect(cellOf({ cell_type: 'markdown', source })).toMatchObject({ plain: false })
    expect(cellOf({ cell_type: 'markdown', source }).cost).toBeLessThan(VIEW_COST / 20)
    expect(cellOf({ cell_type: 'code', source: 'x = 1\n'.repeat(200) }).cost).toBeLessThan(VIEW_COST / 20)
  })
})

describe('outputFrame', () => {
  const page = pageOf(
    '<LINK rel=stylesheet href=https://example.com><meta http-equiv=refresh content="0;url=https://example.com"><base href=https://example.com><a href="https://example.com">site</a><abbr>ok</abbr><img src=https://example.com/x.png>',
  )

  it('lets nothing load, whatever the output asks for', () => {
    expect(page.indexOf('Content-Security-Policy')).toBeLessThan(page.indexOf('site'))
    expect(page).toContain("default-src 'none'; img-src data:; style-src 'unsafe-inline'")
  })

  it('plays nothing, however its address is written, and says so', () => {
    for (const html of [
      '<audio controls src="data:audio/wav;base64,UklGRiQAAABXQVZF">Not supported</audio>',
      `<audio src="d${'\t'.repeat(10)}ata:audio/x-mpe\tgurl;base64,I0VYVE0z"></audio>`,
      '<video><source src="data:image/png;base64,I0VYVE0z" type="video/mp4"></video>',
    ]) {
      expect(pageOf(html)).not.toContain('media-src')
      expect(shown({ 'text/html': html })).toMatchObject({ kind: 'text', note: expect.stringContaining('Scripts, sound, video') })
      expect(shown({ 'text/html': `<b>x</b>${html}` })).toMatchObject({ kind: 'html', note: expect.stringContaining('Scripts, sound, video') })
    }
  })

  it('leaves no way out in a formula, and the parts of a drawing', () => {
    for (const link of ['href="https://example.com"', "HREF = 'https://example.com'", 'href=//e.com', 'title="<" href=x', 'xlink:href=x']) {
      const page = pageOf(`<MATH ${link}><mi>x</mi></MATH>`)
      expect(page).not.toMatch(/<\/?math/i)
      expect(page).toContain('<mi>x</mi>')
    }
    expect(pageOf('<math><mi>x</mi></math>')).toContain('<math><mi>x</mi></math>')
    const drawing = '<svg><defs><path id="g"/></defs><use xlink:href="#g"/></svg>'
    expect(pageOf(drawing)).toContain('xlink:href="#g"')
    expect(pageOf(`${drawing}<math><mi>x</mi></math>`)).toContain('<math>')
    // One half stays one, beside a link.
    expect(pageOf('<math><mfrac><mn>1</mn><mn>2</mn></mfrac></math><a href="https://example.com">x</a>')).toContain('<math><mfrac>')
    expect(pageOf('<pre>href=1</pre>')).toContain('<pre>href=1</pre>')
  })

  it('lets no saved HTML multiply itself', () => {
    const bomb = `<p>${Array.from({ length: 200 }, (_, at) => `<b a${at}>`).join('')}${'<p>x'.repeat(2500)}`
    const tags = (html: string) => tree(pageOf(html)).querySelectorAll('*').length
    expect(tags(bomb)).toBeLessThan(4000)
    for (const tag of ['A', 'big', 'code', 'em', 'font', 'i', 'nobr', 's', 'small', 'strike', 'strong', 'tt', 'u']) {
      expect(tags(bomb.replaceAll('<b ', `<${tag} `))).toBeLessThan(4000)
    }
    // Closing tags that close nothing are elements too.
    for (const stray of ['</p>', '</br>']) expect(shown({ 'text/html': `x${stray.repeat(40_000)}` })).toMatchObject({ kind: 'text', note: expect.stringContaining('too large') })
  })

  it('keeps the look of an ordinary output, and every span', () => {
    const html = '<style>b { color: red }</style><b>x</b> <font color="red" size="5">y</font><table><tr><td rowspan="120"><td colspan="100%"></table>'
    expect(pageOf(html)).toContain(`<body>${html}</body>`)
    // The last row comes before the end of a span, whatever it says.
    expect(htmlCost(`<tr><td rowspan=65534>x${'<tr><td>1'.repeat(1000)}`)).toBeLessThan(4000)
  })

  it('counts the room that spans take, however they are written', () => {
    const wide = (span: string) => shown({ 'text/html': `<table><tr>${`<td ${span}>x`.repeat(100)}</table>` })
    expect(shown({ 'text/html': `<table>${'<col span=1000>'.repeat(100)}</table>` })).toMatchObject({ kind: 'text' })
    for (const span of ['colspan=1000', 'colspan = "9999"', 'COLSPAN=\'&#49;000\'', 'colspan="+1000"', 'colspan="1&#48;00"']) expect(wide(span)).toMatchObject({ kind: 'text' })
    expect(wide('colspan=20')).toMatchObject({ kind: 'html' })
    const stairs = '<tr><td rowspan=65534>'
    expect(shown({ 'text/html': `<table>${stairs.repeat(1000)}</table>` })).toMatchObject({ kind: 'text' })
  })

  it('draws a drawing without its namespaces, and one that is only HTML', () => {
    const bare = shown({ 'image/svg+xml': '<svg width="10"><circle r="3"/><use xlink:href="#a"/></svg>' })
    expect(bare).toMatchObject({ kind: 'image' })
    const drawn = decodeURIComponent(bare.kind === 'image' ? bare.src.slice(bare.src.indexOf(',') + 1) : '')
    expect(new DOMParser().parseFromString(drawn, 'image/svg+xml').querySelector('circle')?.namespaceURI).toBe('http://www.w3.org/2000/svg')
    expect(shown({ 'image/svg+xml': '<svg width=10><circle r=3></svg>' })).toMatchObject({ kind: 'html' })
  })

  it('gives a drawing that has no size of its own that of its view box: as an image it would have no width', () => {
    const sizeOf = (attributes: string) => {
      const output = shown({ 'image/svg+xml': `<svg ${attributes}><rect width="100%" height="9"/></svg>` })
      if (output.kind !== 'image') return output.kind
      const page = new DOMParser().parseFromString(decodeURIComponent(output.src.slice(output.src.indexOf(',') + 1)), 'image/svg+xml')
      expect(page.querySelector('rect')?.getAttribute('width')).toBe('100%')
      return [page.documentElement.getAttribute('width'), page.documentElement.getAttribute('height')]
    }
    // Mermaid, then D2.
    expect(sizeOf('width="100%" style="max-width: 638.90625px;" viewBox="4 4 638.90625 190"')).toEqual(['638.90625', '190'])
    expect(sizeOf("viewBox='-10,-10,300,200.5' height='auto'")).toEqual(['300', '200.5'])
    expect(sizeOf('width="300pt" height="210pt" viewBox="0 0 30 21"')).toEqual(['300pt', '210pt'])
    expect(sizeOf('width="100%" height="190" viewBox="0 0 30 21"')).toEqual(['100%', '190'])
    for (const box of ['0 0 0 5', '0 0 x 5', '1 2 3', `${'1'.repeat(300_000)}`]) expect(sizeOf(`viewBox="${box}"`)).toEqual([null, null])
  })

  it('keeps the linked nodes of a graph, without their links', () => {
    const graph = '<svg><g id="a_node1"><a xlink:href="https://example.com" xlink:title="tip"><ellipse rx="3"/><text>node</text></a></g><text><a href="https://example.com">label</a></text></svg><p><a href="https://example.com">site</a></p>'
    const page = tree(pageOf(graph))
    expect(page.querySelectorAll('a')).toHaveLength(0)
    expect(page.querySelector('ellipse')?.parentElement?.localName).toBe('g')
    expect([...page.querySelectorAll('text')].map((label) => label.textContent)).toEqual(['node', 'label'])
    expect(page.querySelector('tspan')?.textContent).toBe('label')
    expect(page.querySelector('p')?.textContent).toBe('site')
    const after = tree(pageOf('<svg><text x="1"/><a xlink:href="https://example.com"><rect width="9"/></a></svg>'))
    expect(after.querySelector('rect')?.parentElement?.localName).toBe('g')
  })

  it('counts what stands after data: too', () => {
    const text = `data:${'x'.repeat(4_000_000)}`
    for (const html of [text, `<b title="${text}">x</b>`, `<xmp><img src="data:image/png;base64,${'A'.repeat(3_000_000)}">`]) {
      const output = shown({ 'text/html': html, 'text/plain': 'words' })
      expect(output.kind === 'text' ? output.note : pageOf(html)).toMatch(/too large|<off-xmp/)
    }
    expect(shown({ 'text/html': `<img src="data:image/png;base64,${'A'.repeat(3_000_000)}">` })).toMatchObject({ kind: 'html' })
  }, 60_000)

  it('hides no picture that is in the file, however it is written', () => {
    const page = pageOf('<img SRC="DATA:image/png;base64,AAAA"><img srcset="data:image/png;base64,AAAA">')
    const document = new DOMParser().parseFromString(page, 'text/html')
    const hidden = /(img:not\([^{]*\)) \{ display: none/.exec(page)?.[1] ?? 'img'
    expect(document.querySelectorAll('img')).toHaveLength(2)
    expect(document.querySelectorAll(hidden)).toHaveLength(0)
  })

  it('leaves no tag that leads out of the frame', () => {
    const body = page.slice(page.indexOf('<body>'))
    expect(body).not.toMatch(/<\/?(?:a|link|meta|base|form|iframe)[\s/>]/i)
    expect(body).toContain('site')
    expect(body).toContain('<abbr>ok</abbr>')
  })
})
