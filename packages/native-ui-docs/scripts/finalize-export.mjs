/**
 * Runs right after the static `next build` (`pnpm run build:static`): lays out/ the way iii.dev serves it, in dist/.
 *
 * Next leaves the base path out of the files' names, and iii.dev's bucket holds the whole site. Its edge function
 * (iii-hq/iii, infra/terraform/website/cloudfront_functions/redirects.js) sends /components to components.html and
 * /components/<page> to components/<page>.html; a path with an extension is served as it is. So:
 *
 *   out/index.html, .txt     -> dist/components.html, .txt   (the home, and what the router reads to go back to it)
 *   out/md/<slug>            -> dist/components/<slug>.md    (the rewrite of next.config.ts, done to the files)
 *   out/404.html, _not-found -> left out: a missing file is iii.dev's to answer
 *   the rest                 -> dist/components/
 */
import { existsSync, readdirSync } from 'node:fs'
import { cp, mkdir, rename, rm } from 'node:fs/promises'
import { dirname, extname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const out = join(root, 'out')
const dist = join(root, 'dist')
const site = join(dist, 'components')

if (!existsSync(join(out, 'index.html'))) throw new Error('finalize-export: no out/index.html, run `next build` first')

await rm(dist, { recursive: true, force: true })
await mkdir(dist, { recursive: true })
await rename(out, site)
for (const ext of ['html', 'txt']) await cp(join(site, `index.${ext}`), `${site}.${ext}`)
for (const slug of readdirSync(join(site, 'md'))) await rename(join(site, 'md', slug), join(site, `${slug}.md`))
for (const name of ['md', 'index.html', 'index.txt', '404.html', '_not-found', '_not-found.html', '_not-found.txt'])
  await rm(join(site, name), { recursive: true, force: true })

const files = readdirSync(dist, { recursive: true, withFileTypes: true })
  .filter((f) => f.isFile())
  .map((f) => relative(dist, join(f.parentPath, f.name)))

// The edge adds .html to a path without an extension, so nobody could ever ask for such a file.
const lost = files.filter((f) => !extname(f))
const missing = [
  'components.html',
  'components/index.md',
  'components/playground.html',
  'components/lab/lab.js',
  'components/llms.txt',
  'components/catalog.json',
].filter((f) => !files.includes(f))
if (lost.length || missing.length) {
  throw new Error(
    `finalize-export: no extension: ${lost.join(', ') || 'none'}; missing: ${missing.join(', ') || 'none'}`,
  )
}
console.log(`native-ui-docs: ${files.length} files in dist/, ${files.filter((f) => f.endsWith('.html')).length} pages`)
