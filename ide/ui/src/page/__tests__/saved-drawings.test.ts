// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { type NotebookOutput, readNotebook } from '../notebook'
import { savedFrame, withColours } from '../saved-html'

const pageOf = (html: string) => savedFrame(html)?.page ?? ''
function shown(data: object): NotebookOutput {
  const read = readNotebook(JSON.stringify({ nbformat: 4, cells: [{ cell_type: 'code', source: '', outputs: [{ output_type: 'display_data', data }] }] }))
  if (read.kind !== 'notebook') throw new Error(read.kind)
  return read.notebook.cells[0].outputs[0]
}
/** Whether it is shown at once, as a drawing or on a page: nothing is lost, so
    anything else waits. */
function atOnce(data: { 'image/svg+xml': string } | { 'text/html': string }): boolean {
  const output = shown(data)
  if (output.kind !== 'image' && output.kind !== 'html') throw new Error(`it is lost: ${output.note}`)
  return output.waits !== true
}
const svg = (parts: string) => `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">${parts}</svg>`
const both = (parts: string) => [atOnce({ 'image/svg+xml': svg(parts) }), atOnce({ 'text/html': `<p>x</p>${svg(parts)}` })]
const png = '<img src="data:image/png;base64,AAAA">'
// Ten levels of ten: a billion elements.
let nested = '<path id="l0" d="M0 0h1"/>'
for (let at = 1; at <= 9; at++) nested += `<g id="l${at}">${`<use xlink:href="#l${at - 1}"/>`.repeat(10)}</g>`
const bomb = `${nested}<use xlink:href="#l9"/>`

describe('a drawing that is shown at once', () => {
  it('is one of matplotlib, Graphviz or an icon set', () => {
    for (const parts of [
      // A tick, a label, a clipped line, a picture and a hatched bar.
      `<defs><style type="text/css">*{stroke-linejoin: round; stroke-linecap: butt}</style></defs>
<g id="figure_1"><g id="xtick_1"><g id="line2d_1"><defs><path id="m549be218d9" d="M 0 0 L 0 3.5" style="stroke: #000000"/></defs><g><use xlink:href="#m549be218d9" x="57.6" style="stroke: #000000"/></g></g>
<g id="text_1"><g transform="scale(0.1 -0.1)"><defs><path id="DejaVuSans-Oblique-61" d="M 0 0"/></defs><use xlink:href="#DejaVuSans-Oblique-61"/><use xlink:href="#DejaVuSans-Oblique-61" x="63.6"/></g></g></g>
<path d="M 0 0" clip-path="url(#p1)" style="fill: none"/><g clip-path="url(#p1)"><image xlink:href="data:image/png;base64,
AAAA
"/></g><path style="fill: url(#h1); stroke: #000000"/></g>
<defs><clipPath id="p1"><rect width="9"/></clipPath><pattern id="h1" patternUnits="userSpaceOnUse"><rect/><path d="M 0 0"/></pattern></defs>`,
      '<g id="node1" class="node"><title>a</title><g id="a_node1"><a xlink:href="https://example.com/#x" xlink:title="url(x"><ellipse fill="url(#node1_l_0)"/><text>a</text></a></g></g><defs><linearGradient id="node1_l_0"><stop offset="0" style="stop-color:gold;stop-opacity:1.;"/></linearGradient></defs>',
      // A scatter plot of ten thousand points.
      `<path id="p" d="${'M 0 1.5 C 0.4 1.5 0.8 1.3 1.1 1.1 '.repeat(8)}"/>${'<use xlink:href="#p" x="1" y="2"/>'.repeat(10_000)}`,
      '<defs><symbol id="icon-database"><path/><path/></symbol></defs><use xlink:href="#icon-database"/>',
      `<clipPath id="clip1"><rect/></clipPath><g clip-path="url('#clip1')"><path style="fill: rgb(1,2,3)"/></g>`,
      '<style>text{font-family:"Open Sans"} /* a comment */ .a{--x:1;fill:var(--x)}</style><text class="a">a</text>',
      '<style>@font-face{font-family:x;src:url("data:font/woff2;base64,AAAA")}</style><text>a</text>',
    ])
      expect(both(parts), parts.slice(0, 90)).toEqual([true, true])
    const graph = `<?xml version="1.0"?><!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.0//EN" "http://www.w3.org/TR/2001/REC-SVG-20010904/DTD/svg10.dtd" [\n <!ATTLIST svg xmlns:xlink CDATA #FIXED "http://www.w3.org/1999/xlink">\n]>${svg('<path/>')}`
    expect(atOnce({ 'image/svg+xml': graph })).toBe(true)
  })

  it('is on the page of xarray, scikit-learn or a table with an icon', () => {
    const icon = svg('<path/>')
    for (const html of [
      `<style>/* xarray */ :root{--xr-font-color0: var(--jp-content-font-color0, rgba(0, 0, 0, 1))} .a:before{content: "►"} .b:before{content:"\\25BA"}</style>${svg('<defs><symbol id="icon-database"><path/></symbol></defs>')}<svg class="icon"><use xlink:href="#icon-database"></use></svg>`,
      `<style>td{background:url(img/a.png)} p{background:url("https://example.com/a.png")}</style><table><tr><td>1</td></tr></table>${icon}${png}`,
      `<style>i::before{content:"\\f0c9"}</style><i></i>${png}`,
      `<style>/* don't */ td{color:red}</style><td>1</td>${png}<img src="data:image;base64,iVBORw0KGgo="><img src="data:image/avif;base64,AAAA">`,
      `<svg><image href="https://example.com/a.png"/></svg>${png}`,
      // Without a drawing there is nothing to ask, whatever the styles say.
      `<style>.md\\:flex{display:flex} p::after{content:"\\a"} td{width:1px\\9;background:url("data:image/svg+xml,%3Csvg/%3E")} @import "a.css";</style><p>x</p>`,
      '<a href="data:,a">x</a><img src="data:image/svg+xml;base64,PHN2Zy8+">',
    ])
      expect(atOnce({ 'text/html': html }), html.slice(0, 90)).toBe(true)
  })
})

describe('a drawing that waits', () => {
  it('has parts that use parts, however that is written', () => {
    const forms = [
      bomb,
      bomb.replaceAll('"#l', '"#%6c'),
      bomb.replaceAll('"#l', '"#l&#10;'),
      bomb.replaceAll('"#l', '"#x#l').replaceAll('id="l', 'id="x#l'),
      '<use id="u" href="#v"/><use id="v" href="#u"/>',
      `<g id="a">${'<path/>'.repeat(300)}</g>${'<use href="#a"/>'.repeat(100)}`,
      '<path id="a"/><use href="#a"/><g><use><set attributeName="href" to="#a"/></use></g>',
      `${'<g id="g1">'}${'<use><set attributeName="href" to="#g2"/></use>'.repeat(10)}</g><g id="g2"><rect/></g>`,
      '<rect><animate attributeName="x" values="0;10"/></rect>',
      '<linearGradient id="a"><stop/></linearGradient><linearGradient id="b" xlink:href="#a"/><rect fill="url(#b)"/>',
      '<g xml:base="data:image/svg+xml,x"><use href="#a"/></g>',
      `<foreignObject>${png}</foreignObject>`,
      `<foreignObject>${svg('<path/>')}</foreignObject>`,
      // A thousand letters weigh as much as an element.
      `<text id="t">${'letters '.repeat(1250)}</text>${'<use href="#t"/>'.repeat(3000)}`,
      `<path id="t" d="${'M0 0h1'.repeat(2000)}"/>${'<use href="#t"/>'.repeat(3000)}`,
    ]
    for (const form of forms) expect(both(form), form.slice(0, 90)).toEqual([false, false])
    // An address of another kind stands before the one that counts.
    expect(atOnce({ 'image/svg+xml': svg(bomb).replace('<svg ', '<svg xmlns:z="urn:z" ').replaceAll('<use ', '<use z:href="#l0" ') })).toBe(false)
  })

  it('names a part in a style in any but the plain way', () => {
    /** Ten patterns in ten patterns, each named by `ref`. */
    const chain = (ref: (at: number) => string) =>
      `${Array.from({ length: 9 }, (_, at) => `<pattern id="m${at}">${`<path d="M0 0h1" ${ref(at + 1)}/>`.repeat(10)}</pattern>`).join('')}<pattern id="m9"><path d="M0 0h1"/></pattern><path d="M0 0h1" ${ref(0)}/>`
    const styles: ((name: string) => string)[] = [
      (name) => `fill:url(#${name})`,
      (name) => `/*url('data:image/png,*/fill:url(#${name})/*')*/`,
      (name) => `/*url('https:*/fill:url(#${name})/*')*/`,
      (name) => `/*url('data:font/a,*/fill:url(#${name})/*')*/`,
      (name) => `--a:&quot;url('data:image/png,&quot;;fill:url(#${name});--b:&quot;')&quot;`,
      (name) => `fill:url(/**/#${name})`,
      (name) => `fill:URL( '#${name}' )`,
      (name) => `fill:u\\72l(#${name})`,
      (name) => `fill:url(\\23${name})`,
      (name) => `fill:url(\\e9 #${name})`,
      (name) => `fill:image-set('#${name}' 1x)`,
      (name) => `fill:src('#${name}')`,
      (name) => `fill:-moz-element(#${name})`,
      (name) => `fill:url(' #${name}')`,
      (name) => `fill:url(about:srcdoc#${name})`,
      (name) => `filter:url(#${name})`,
      (name) => `mask:url(#${name})`,
      (name) => `marker-start:url(#${name})`,
      (name) => `fill:url(a.svg#${name})`,
    ]
    for (const style of styles) expect(both(chain((at) => `style="${style(`m${at}`)}"`)), style('m')).toEqual([false, false])
    expect(both(chain((at) => `fill="/*url('data:image/png,*/url(#m${at})/*')*/"`))).toEqual([false, false])
    const sheet = (rules: string, more = '') => `<style>${rules}</style>${chain((at) => `class="r${at}"`)}${more}`
    const rules = Array.from({ length: 10 }, (_, at) => `.r${at}{fill:url(#m${at})}`).join('')
    for (const drawing of [
      sheet(rules),
      sheet(`/*url('data:image/png,*/${rules}/*')*/`),
      '<style>.a{fill:url(#g)}</style><linearGradient id="g"><stop/></linearGradient><rect class="a"/>',
      '<style>@font-face{src:url(data:font/woff2;base64,AAAA)}</style><path id="p"/><use href="#p"/>',
      '<style>@import "a.css";</style><path/>',
      // The text of the tag is no part of the style: `url(` is.
      `<style>.a{fill:u<g>z</g>rl(#p)}</style><pattern id="p"><rect class="a"/></pattern><rect class="a"/>`,
      // A name of its own on the outside, and one that is handed down.
      `<g style="${Array.from({ length: 10 }, (_, at) => `--m${at}:url(#m${at})`).join(';')}">${chain((at) => `style="fill:var(--m${at})"`)}</g>`,
      `<g fill="url(#a)" stroke="url(#b)"><pattern id="a">${'<path/>'.repeat(100)}</pattern><pattern id="b">${'<path/>'.repeat(100)}</pattern></g>`,
    ])
      expect(both(drawing), drawing.slice(0, 90)).toEqual([false, false])
  })

  it('stands behind an address or in a file that says more than its elements', () => {
    const plain = `data:image/svg+xml;base64,${btoa(svg(bomb))}`
    for (const other of [
      `<img src="${plain}">`,
      '<img src="data:image/s&#118;g+xml,x">',
      '<img src="da\tta:image/svg+xml,x">',
      '<img src="data&colon;image/svg+xml,x">',
      '<img srcset="a.png 1x, data:image/%73vg+xml,x 2x">',
      '<img src="data:;base64,PHN2Zy8+">',
      '<p style="background:u\\72l(\\64 ata:image/svg+xml,x)">y</p>',
      '<style>p{background:url("da\tta:image/svg+xml,x")}</style>',
      '<svg><image href="data:image&#47;svg+xml,x"/></svg>',
      '<svg><rect fill="url(data&colon;image/svg+xml,x)"/></svg>',
    ])
      expect(atOnce({ 'text/html': `<b>x</b><svg><path/></svg>${png}${other}` }), other.slice(0, 90)).toBe(false)
    for (const drawing of [
      `<!DOCTYPE svg [<!ENTITY a "b">]>${svg('')}`,
      `<?xml-stylesheet href="data:text/css,x"?>${svg('')}`,
      svg(`<image href="${plain}"/>`),
      svg('<image href="data:image/s&#118;g+xml,x"/>'),
      svg('<image href="https://example.com/a.png"/>'),
      svg('<foreignObject><link xmlns="http://www.w3.org/1999/xhtml" rel="stylesheet" href="data:text/css,x"/></foreignObject>'),
      svg(`<foreignObject><object xmlns="http://www.w3.org/1999/xhtml" data="${plain}"/></foreignObject>`),
    ])
      expect(atOnce({ 'image/svg+xml': drawing }), drawing.slice(0, 90)).toBe(false)
  })

  it('is looked for on the page that is shown, not on the one that was saved', () => {
    for (const inner of [svg(bomb), `<svg><path/></svg><img src="data&colon;image/svg+xml,x">`]) {
      for (const html of [
        inner,
        `<frameset></frameset>${inner}`,
        `<frameset>${inner}`,
        `<math href="#x"><style><!--</style></math>${inner}<!-- --></style></math>`,
        `<noscript>${inner}</noscript>`,
        `</body></html><body>${inner}`,
        `<svg><foreignObject>${inner}</foreignObject></svg>`,
      ])
        expect(atOnce({ 'text/html': html }), html.slice(0, 90)).toBe(false)
    }
    // Here the drawing comes to nothing: it stays text.
    const page = new DOMParser().parseFromString(pageOf(`<title>${svg(bomb)}</title>`), 'text/html')
    expect(page.querySelectorAll('use')).toHaveLength(0)
    expect(pageOf(`<div><template shadowrootmode="open">${svg(bomb)}</template></div>`)).not.toContain('<template')
    // A link in a formula would lead away, also after a click: its source shows.
    expect(shown({ 'text/html': `<math href="https://example.com"><![CDATA[>${'<math href="https://example.com"><mi>x</mi></math>'}]]></math>`, 'text/plain': 'words' }).kind).toMatch(/text|html/)
  })
})

describe('the page of a frame', () => {
  it('has the same policy and the same parts, whether it waits or not', () => {
    const policy = (html: string) => /Content-Security-Policy" content="([^"]*)"/.exec(pageOf(html))?.[1]
    expect(policy(`${png}${svg(bomb)}`)).toBe("default-src 'none'; img-src data:; style-src 'unsafe-inline'")
    for (const html of [png, '<b>x</b>', svg('<path/>')]) expect(policy(html)).toBe(policy(svg(bomb)))
    expect(pageOf(svg(bomb))).toContain(svg(bomb))
  })

  it('changes no text, and names only what it leaves out', () => {
    const html = '<table><tr><td>Metadata: image/tiff files, cut-off: 5</td><td>data:image/svg+xml;base64,PHN2</td></tr></table>'
    expect(shown({ 'text/html': html })).toEqual({ kind: 'html', cost: expect.any(Number), frame: expect.objectContaining({ page: expect.stringContaining(html), copies: 0 }) })
    for (const nothing of ['<canvas></canvas>', '<img alt="">']) expect(shown({ 'text/html': nothing }).note, nothing).toContain('Nothing of this output can be shown')
    expect(shown({ 'text/html': '<div><style>b{}</style> </div>' })).toMatchObject({ note: 'This output is empty.' })
    expect(shown({ 'text/html': '<style>p{background:url(https://example.com/a.png)}</style><p>x</p>' }).note).toContain('from the web')
  })

  it('takes the colours of the page', () => {
    const page = withColours(pageOf('<b>colours { }</b>'), { dark: true, ink: 'white', panel: 'black', edge: 'gray' })
    expect(page).toContain('color-scheme: dark')
    expect(page).toContain('background: black; color: white')
    expect(page).toContain('<b>colours { }</b>')
  })
})

it('takes a time in step with the size, whatever a style is made of', () => {
  const start = performance.now()
  const size = 1_000_000
  for (const piece of [' ', 'url(', 'url(http:', 'url(data:font/a;', "url('", 'url("a")', 'url(#a)', '\\', '\\25 ', 'data:', '@import ', 'url(a ', "/*url('", 'd ', '--', 'fill:url(#a);']) {
    const text = `url(${piece.repeat(size / piece.length)}`
    const quoted = text.replaceAll('"', '&quot;')
    shown({ 'text/html': `<svg></svg><style>${text}</style>` })
    shown({ 'text/html': `<svg><rect fill="${quoted}"/></svg><p style="${quoted}">x</p>` })
    shown({ 'image/svg+xml': svg(`<style>${text}</style>`) })
    shown({ 'image/svg+xml': svg(`<rect style="${quoted}"/>`) })
  }
  // Growing with its square, one of them alone would take half an hour.
  expect(performance.now() - start).toBeLessThan(90_000)
}, 120_000)

describe('a drawing inside a picture of a page', () => {
  const page = (parts: string) => atOnce({ 'text/html': `<p>x</p>${parts}` })
  const address = (parts: string) => `data:image/svg+xml;base64,${btoa(svg(parts))}`

  it('waits, however its address is written', () => {
    const drawing = address(bomb)
    for (const parts of [
      `<img src="${drawing}">`,
      `<img src="${drawing.replace(':', '&#58;').replace('svg', '&#115;vg')}">`,
      `<img alt=">" src="${drawing.replace('svg', '&#115;vg')}">`,
      `<img src="${drawing.replace('svg', 's\nvg')}">`,
      `<img style="display:inline" src="${drawing.replace('data', 'da\nta')}">`,
      `<img srcset="${drawing} 1x">`,
      `<p style="background:url(${drawing})">x</p>`,
      `<style>p { background: url(${drawing}) }</style>`,
      `<style>p { background: url("${drawing.replace('svg', 's\\76g')}") }</style>`,
      `<style>p { background: u\\72l("${drawing.replace('data', 'da\\74 a')}") }</style>`,
      `<style>p { background: image-set("${drawing}" 1x) }</style>`,
      // What looks like a comment, and is none.
      `<style>p::before{content:"/*"} p{background:url(${drawing})} p::after{content:"*/"}</style>`,
      `<p style='--a:"/*"; background:url(${drawing})'>x</p>`,
      `<p style="--a:\\/*;background:url(${drawing})">x</p>`,
      `<style>i{background:url(data:image/png,/*)} p{background:url(${drawing})}</style>`,
      `<style>p{background:url("data:image/svg+xml,${encodeURIComponent(svg(`/*${bomb}*/`))}")}</style>`,
      `<img srcset="${png.slice(10, 36)} 1x,${drawing} 2x">`,
      // Where a browser splits the text in another way.
      `<style>p{background:u\\72 l(${drawing})}</style>`,
      `<style>p{background:url("${drawing.replace('data', 'da\\\fta')}")}</style>`,
      `<p style='background:url("\\&#13;&#10;${drawing}")'>x</p>`,
      `<style>#url(a')"'){}p{background:url(${drawing})}/*"*/</style>`,
      `<style>@url(a')"');p{background:url(${drawing})}/*"*/</style>`,
      `<style><!--url(a'){}p{background:url(${drawing})}/*'*/</style>`,
      `<style>i{color:url(\u00a0")}p{background:url(${drawing})}/*"*/</style>`,
      `<img srcset="data:image/png,x 1d,${drawing} 2x">`,
      `<img srcset="data:image/png,x 1x,&#1;${drawing} 2x">`,
      `<img srcset="data:image/png,x 1x,${drawing} 2x">`,
      // Rules from outside its elements, and bytes that say something else.
      `<img src="data:image/svg+xml,${encodeURIComponent(`<?xml-stylesheet type="text/css" href="data:text/css,rect{fill:url(%23c)}"?>${svg('<rect/>')}`)}">`,
      `<img src="data:image/svg+xml;charset=gbk;base64,${btoa(svg('<path/>'))}">`,
      `<img src="data:image/svg+xml;base64,${btoa(`<?xml version="1.0" encoding="gbk"?>${svg('<path/>')}`)}">`,
    ])
      expect(page(parts), parts.slice(0, 60)).toBe(false)
  })

  it('waits when it is a large one, or one of very many', () => {
    expect(page(`<img src="${address(`<path d="${'M0 0h1'.repeat(20_000)}"/>`)}">`)).toBe(false)
    expect(page(`<img src="${address('<path/>'.repeat(150))}">`.repeat(400))).toBe(false)
  })

  it('takes no time over a long style', () => {
    const start = performance.now()
    for (const style of [`url(${' '.repeat(300_000)}x y)`, '/*'.repeat(150_000), '"'.repeat(300_000), '\\'.repeat(300_000), 'url('.repeat(75_000), 'a'.repeat(300_000)])
      page(`<style>svg{background:${style}}</style>`)
    page(`<img alt="svg" srcset="${','.repeat(300_000)}x">`)
    expect(performance.now() - start).toBeLessThan(5_000)
  })

  it('does not hold up an icon, other pictures, or a text about them', () => {
    const icon = address('<path d="M0 0h1"/>')
    for (const parts of [
      `<img src="${icon}">`,
      `<style>p { background: url("${icon}") }</style>`,
      // As Bootstrap writes them.
      `<style>.a { background: url("data:image/svg+xml,%3csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3e%3cpath fill='none' stroke='%23343a40' d='m2 5 6 6 6-6'/%3e%3c/svg%3e") }</style>`,
      '<style>/* svg data: see below */ p { color: red }</style>',
      // A table of pandas, whose cells are called `data`.
      '<style>#T td.data:hover { color: red }</style><table id="T"><tr><th>&nbsp;</th><td class="data" style="--data:1">1</td></tr></table>',
      '<a href="https://example.com/?a=1&amp;q=data:abc">x</a>',
      `<img srcset="${icon} 2x">`,
      png,
      '<img alt="a &amp; b" src="data:image/png;base64,AAAA">',
      '<p>how to save an svg</p>',
      '<table><tr><td title="a &lt; b">1 &amp; 2</td></tr></table>',
    ])
      expect(page(parts), parts.slice(0, 60)).toBe(true)
  })
})
