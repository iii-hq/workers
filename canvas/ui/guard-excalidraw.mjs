/**
 * The places where excalidraw reaches outside the scene, each replaced by a
 * name from src/freeform/guard.tsx. The patterns follow the pinned version's
 * minified code. A bump that moves or copies one of these lines stops the
 * build; a new place that a new version brings has to be looked for by hand.
 */

import { readFile, writeFile } from 'node:fs/promises'
import esbuild from 'esbuild'

const GUARDS = [
  // The frame of an `iframe` or `embeddable` element.
  { name: 'frame', find: /\("iframe",\{ref:/g, put: '(CanvasFrame,{ref:' },
  // A picture of the scene, on the board and in a PNG.
  {
    name: 'picture',
    find: /(new Image;[^;]{0,80}\.src=)([\w$]+)\}/g,
    put: '$1canvasPicture($2)}',
  },
  // The same picture in an SVG.
  {
    name: 'picture in an svg',
    find: /\.setAttribute\("href",([\w$]+\.dataURL)\)/g,
    put: '.setAttribute("href",canvasPicture($1))',
  },
  // An embed in an SVG is a link, never a frame.
  { name: 'embed in an svg', find: /[\w$]+\.renderEmbeddables===!1\|\|/g, put: '!0||' },
  // The library's drawings: in its panel and in its publish dialog.
  {
    name: 'library drawing',
    find: /([\w$]+)\.innerHTML=([\w$]+)\.outerHTML/g,
    put: 'canvasDrawing($1,$2)',
    times: 2,
  },
  // The field a frame is renamed in takes the board's colour, and only that.
  {
    name: 'frame name',
    find: /\bbackground:(this\.state\.viewBackgroundColor)/g,
    put: 'backgroundColor:$1',
  },
  // Pasted HTML gives its text; its pictures are only addresses.
  {
    name: 'pasted picture',
    find: /&&[\w$]+\.push\(\{type:"imageUrl",value:[\w$]+\}\)/g,
    put: '',
  },
  // A font comes from the worker (src/freeform/asset-path.ts) or is the system's.
  {
    name: 'font from another host',
    find: /[\w$]+\.push\(new URL\([\w$]+,[\w$]+\.ASSETS_FALLBACK_URL\)\),/g,
    put: '',
  },
  // The Chinese font: 12 MB in 209 files.
  {
    name: 'chinese font',
    find: /,\.\.\.[\w$]+(\),[\w$]+\([\w$]+,\.\.\.[\w$]+\),[\w$]+\._initialized=!0)/g,
    put: '$1',
  },
  // Excalidraw's servers draw with this one; the editor doesn't offer it.
  { name: 'liberation font', find: /("Liberation Sans"),\.\.\.[\w$]+/g, put: '$1' },
  // An SVG carries its fonts; it names no address for one that didn't come.
  {
    name: 'font in an svg',
    find: /(\.then\(([\w$]+)=>)(`@font-face )/g,
    put: '$1$2.startsWith("data:")&&$3',
  },
]

const guardExcalidraw = {
  name: 'guard-excalidraw',
  setup(build) {
    const found = new Map()
    build.onStart(() => found.clear())
    build.onLoad(
      { filter: /@excalidraw\/excalidraw\/dist\/prod\/[^/]+\.js$/ },
      async ({ path }) => {
        let contents = await readFile(path, 'utf8')
        for (const { name, find, put } of GUARDS) {
          found.set(name, (found.get(name) ?? 0) + (contents.match(find)?.length ?? 0))
          contents = contents.replace(find, put)
        }
        return { contents, loader: 'js' }
      },
    )
    build.onEnd(() => ({
      errors: GUARDS.filter(({ name, times = 1 }) => found.get(name) !== times).map(
        ({ name, times = 1 }) => ({
          text: `excalidraw changed: "${name}" is in ${found.get(name) ?? 0} places, not ${times} (guard-excalidraw.mjs)`,
        }),
      ),
    }))
  },
}

/** Builds with these lines replaced, and writes nothing when one is not. */
export async function buildGuarded(options) {
  const { outputFiles } = await esbuild.build({
    ...options,
    plugins: [...options.plugins, guardExcalidraw],
    write: false,
  })
  for (const { path, contents } of outputFiles) await writeFile(path, contents)
}
