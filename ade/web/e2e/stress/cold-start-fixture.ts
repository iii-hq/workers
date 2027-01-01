/**
 * Made-up workers for the cold start test: as many page files, of the same
 * total size, as a console with 89 workers installed was measured to load
 * (129 files, about 16.4 MB). Six of those files come with every console, four from
 * the ADE and two from the engine, so the fixture stands in for the other 87
 * workers and their 123 files. Some of them also have a settings form, which
 * nobody opens here, so none of those files may be asked for.
 *
 * The files are generated from a fixed seed: every run, on every machine,
 * serves the same bytes, so a changed count or size comes from the console.
 */

export interface FixtureAsset {
  path: string
  kind: 'script' | 'style' | 'form'
  content: string
}

const WORKERS = 87
/** Some workers ship more than one script, and only some ship a sheet. */
const SCRIPTS = 92
const STYLES = 31
const FORMS = 20
const SCRIPT_BYTES = 15_300_000
const STYLE_BYTES = 700_000

/** mulberry32: a small seeded generator, so the bytes never change. */
function random(seed: number): () => number {
  let state = seed
  return () => {
    state = (state + 0x6d2b79f5) | 0
    let t = Math.imul(state ^ (state >>> 15), 1 | state)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

const WORDS =
  'account action active agent amount archive badge batch board branch cache call card change channel chat check choice client column commit config content copy count create cursor date default delete detail device dialog draft edit empty engine entry error event field file filter folder form frame group handle header history icon image index input item job key label layout limit line link list loading message model name node note number open option order output owner page pane panel path picker plan preview progress prompt provider queue reason record refresh region render reply report request result retry role row run save schedule scope search section select send session setting share show side size sort source span stage start state status step stop store stream style summary switch tab table tag target task text theme thread time title toggle token tool total trace turn type update upload user value version view wait width window worker'.split(
    ' ',
  )

type Pick = () => string

/** Statements shaped like a minified React page, so they pack like one. */
function statement(next: () => number, word: Pick, index: number): string {
  // Numbered: a module may not declare the same function twice.
  let ids = 0
  const id = () => `${word()}${index.toString(36)}_${ids++}`
  const [a, b, c] = [id(), id(), id()]
  switch (Math.floor(next() * 5)) {
    case 0:
      return `function ${a}(e){let{${b}:t,${c}:n}=e;return t?h("div",{className:"${word()}-${word()}",title:"${word()} ${word()} ${word()}"},n):null}`
    case 1:
      return `var ${a}=(e,t)=>e.${b}===t.${c}?{...e,${word()}:t.${word()},${word()}:${Math.floor(next() * 1e6)}}:e;`
    case 2:
      return `async function ${a}(e,t){let n=await e.call("${word()}::${word()}",{${b}:t.${b}});if(!n)throw Error("${word()} ${word()} ${word()} ${word()}");return n.${c}??[]}`
    case 3:
      return `var ${a}={${b}:"${word()} ${word()}",${c}:[${Math.floor(next() * 1e4)},"${word()}"],${id()}:!0};`
    default:
      return `function ${a}(e){switch(e.${b}){case"${word()}":return"${word()} ${word()}";case"${word()}":return"${word()}";default:return e.${c}}}`
  }
}

function rule(scope: string, next: () => number, word: Pick): string {
  const px = () => Math.floor(next() * 48)
  return `[data-iii-ui="${scope}"] .${word()}-${word()}-${px()}{display:flex;gap:${px()}px;padding:${px()}px ${px()}px;color:var(--color-${word()});border-radius:var(--radius-md)}`
}

function fill(
  target: number,
  head: string,
  tail: string,
  part: (index: number) => string,
) {
  const parts = [head]
  let size = head.length + tail.length
  while (size < target) {
    const next = part(parts.length)
    parts.push(next)
    size += next.length
  }
  parts.push(tail)
  return parts.join('')
}

const workerName = (i: number) => `demo-${String(i).padStart(2, '0')}`

export function coldStartAssets(): FixtureAsset[] {
  const assets: FixtureAsset[] = []
  // A few large pages and many small ones, as installed workers have.
  const weights = Array.from({ length: SCRIPTS }, (_, i) => 1 / (i + 4))
  const totalWeight = weights.reduce((sum, weight) => sum + weight, 0)

  for (let i = 0; i < SCRIPTS; i++) {
    const next = random(1_000 + i)
    const word = () => WORDS[Math.floor(next() * WORDS.length)]
    const scope = workerName(i % WORKERS)
    const file = i < WORKERS ? 'page' : 'chat'
    const id = `${scope}-${file}`
    assets.push({
      path: `${scope}/${file}.js`,
      kind: 'script',
      content: fill(
        (SCRIPT_BYTES * weights[i]) / totalWeight,
        'import{createElement as h}from"react";',
        `export default function setup(host){host.pages.register({id:"${id}",title:"${id}",render:()=>h("p",null,"${id}")});(window.__coldStart??=[]).push({id:"${id}",at:performance.now()})}`,
        (index) => statement(next, word, index),
      ),
    })
  }
  for (let i = 0; i < STYLES; i++) {
    const next = random(2_000 + i)
    const word = () => WORDS[Math.floor(next() * WORDS.length)]
    const scope = workerName(i)
    assets.push({
      path: `${scope}/styles.css`,
      kind: 'style',
      content: fill(STYLE_BYTES / STYLES, '', '', () =>
        rule(scope, next, word),
      ),
    })
  }
  for (let i = 0; i < FORMS; i++) {
    const scope = workerName(i)
    assets.push({
      path: `${scope}/settings.js`,
      kind: 'form',
      content: `export default function setup(host){host.configForms.register("${scope}",()=>null)}`,
    })
  }
  return assets
}

export const FIXTURE_SCRIPTS = SCRIPTS
export const FIXTURE_FORMS = FORMS
