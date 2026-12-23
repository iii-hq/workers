// Optional: ADE_WEB points to an already built ade/web with its dependencies installed.
// Run from iii-directory/ui with node --test tests/catalog.browser.mjs.
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { resolve } from 'node:path'
import test from 'node:test'
import { build } from 'esbuild'

const web = resolve(process.env.ADE_WEB || '../../ade/web')
const source = resolve('../../ade/web/src')
const deps = `${web}/node_modules`
const { chromium } = createRequire(`${web}/package.json`)('@playwright/test')
const assets = `${web}/dist/assets`
const css = `${assets}/${readdirSync(assets).find(name => /^index-.*\.css$/.test(name))}`

// Re-export only the Console's actual component imports, without booting its engine client.
const api = readFileSync(`${source}/lib/console-api.ts`, 'utf8')
const exports = [...api.matchAll(/import (\{[^}]*\}) from '(@\/components\/[^']+)'/g)]
  .map(([, names, path]) => `export ${names} from '${path}'`).join('\n')
const bundle = await build({
  external: ['*?worker'],
  minify: true, loader: { '.ttf': 'dataurl', '.svg': 'text', '.png': 'dataurl' },
  bundle: true, write: false, outfile: 'catalog.js', jsx: 'automatic', nodePaths: [deps], logLevel: 'silent',
  alias: { '@': source, react: `${deps}/react`, 'react-dom': `${deps}/react-dom` },
  define: { 'process.env.NODE_ENV': '"production"', 'import.meta.env.DEV': 'false' },
  plugins: [{ name: 'console', setup(b) {
    b.onResolve({filter: /^@iii-dev\/console-ui$/}, () => ({path: 'components', namespace: 'ade'}))
    b.onLoad({filter: /.*/, namespace: 'ade'}, () => ({contents: exports, resolveDir: source}))
  } }],
  stdin: { loader: 'tsx', resolveDir: process.cwd(), contents: `
    import {useState} from 'react'
    import {createRoot} from 'react-dom/client'
    import {KitsView} from './src/kits/KitsView'
    const kit = {id:'iii/kanban', version:'2.0.0', author:{handle:'iii',verified:true}, tags:['kanban'],
      description:'Kanban board', counts:{agents:0,skills:0,workers:0}, agents:[], skills:[], workers:[]}
    const plan = {plan_id:'p', kind:'install', kit:kit.id, to:'1.0.0', files:[], workers:[], functions:[], capabilities:{}, blocking:[], warnings:[]}
    window.calls = []
    const host = {iii:{on:()=>()=>{},observe:()=>()=>{},call:async (fn,p)=>{
      window.calls.push([fn,p])
      switch(fn){
        case 'directory::kits::list': return {kits:[],pending:[]}
        case 'directory::registry::kits::list': return {kits:p.search==='kanb'?[kit]:[],pagination:{has_more:false}}
        case 'directory::registry::kits::info': return {kit:{...kit,version:p.version||kit.version},versions:[{version:'2.0.0'},{version:'1.0.0'}]}
        case 'directory::download-kit': case 'directory::kits::plan': return {plan}
        default: throw Error(fn)
      }
    }}}
    function App(){
      const [route,onRoute] = useState({view:'home'})
      return <KitsView host={host} active panelSide="left" nav={null} route={route} onRoute={onRoute} onOpenEntry={()=>{}}/>
    }
    createRoot(document.querySelector('main')).render(<App/>)` },
}).catch(e => { throw Error(e.errors.map(x=>x.text).slice(0,6).join('\n')) })

for (const width of [390, 900]) test(`keyboard catalog at ${width}px`, async t => {
  const browser = await chromium.launch({channel: process.env.CHROME_CHANNEL})
  t.after(() => browser.close())
  const page = await browser.newPage({ viewport: {width,height:800}, offline:true })
  page.setDefaultTimeout(2500)
  page.on('pageerror', e => t.diagnostic(e.message))
  await page.setContent(`<div data-iii-ui="iii-directory"><main class="dir-shell-body" style="height:100vh"></main></div>`)
  await page.addStyleTag({path:css})
  await page.addStyleTag({path:'styles.css'})
  await page.addScriptTag({content:bundle.outputFiles[0].text})
  const press = key => page.keyboard.press(key)
  const fit = async () => assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('main, .dir-kit-doc, .dir-ui-kit-screen, .dir-ui-kit-scroll, .dir-ui-kit-foot, .dir-ui-kit-head')].filter(el => el.scrollWidth > el.clientWidth+1).map(el=>el.className)), [])
  async function reach(name) {
    for(let i=0;i<16;i++) {
      if(await page.locator('button:focus').evaluateAll(els=>els[0]?.textContent.trim())===name) return
      await press('Tab')
    }
    throw Error(`Cannot reach ${name}: ${await page.locator('main').innerText()}`)
  }
  await page.locator('button').first().waitFor()
  await reach('Install kit')
  await press('Enter')
  await page.waitForSelector('input[type=search]:focus')
  await page.keyboard.type('kanb')
  await page.waitForSelector('[data-result]')
  await fit()
  await press('ArrowDown')
  await press('Enter')
  await page.waitForSelector('[aria-label=Version]')
  await fit()
  await press('Tab')
  await page.waitForSelector('[aria-label=Version]:focus')
  await press('Enter')
  await page.getByRole('option').last().waitFor()
  await press('End')
  await press('Enter')
  await page.waitForFunction(()=>window.calls.some(([fn,p])=>fn.endsWith('::info') && p.version==='1.0.0'))
  await reach('Review install')
  await press('Enter')
  await page.getByText('Not now',{exact:true}).waitFor()
  await fit()
  await reach('Install')
  const calls = await page.evaluate(()=>window.calls)
  assert.deepEqual(calls.filter(([fn])=>fn.endsWith('download-kit')), [['directory::download-kit',{kit:'iii/kanban@1.0.0'}]])
  assert.equal(calls.some(([fn])=>fn.endsWith('::apply')),false)
  await reach('Not now')
  await press('Enter')
  await page.waitForSelector('[data-result]:focus')
  assert.equal(await page.locator('input[aria-label="Search the registry"]').inputValue(),'kanb')
})
