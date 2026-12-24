/**
 * Makes the pictures of files/ that git keeps besides the full ones: each
 * screen of the checkout again at a third of its width, and the four of the
 * page `widths`, which say how wide they are.
 *
 *   SHARP=<path of sharp> node examples/catalog7/draw.mjs
 *
 * sharp isn't a dependency of this package: `SHARP` names one that is
 * installed (node_modules/.pnpm/sharp@…/node_modules/sharp). Only to change a
 * picture: the build and the tests read what files/ has.
 */
import { readdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { WIDTHS } from './fixtures.mjs'

const sharp = createRequire(import.meta.url)(process.env.SHARP ?? 'sharp')
const files = join(dirname(fileURLToPath(import.meta.url)), 'files')

for (const name of readdirSync(files)) {
  if (!/^[a-z-]+\.webp$/.test(name) || name.endsWith('-small.webp')) continue
  const picture = sharp(join(files, name))
  const { width } = await picture.metadata()
  await picture
    .resize(Math.round(width / 3))
    .webp({ quality: 80 })
    .toFile(join(files, name.replace('.webp', '-small.webp')))
}

/** A phone's screen that says how wide its file is, with a line at each edge to see where it is cut. */
const TONES = ['#7C3AED', '#2563EB', '#0D9488', '#B7791F']
for (const [i, w] of WIDTHS.entries()) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${2 * w}" viewBox="0 0 320 640">
<rect width="320" height="640" fill="${TONES[i]}"/><rect x="4" y="4" width="312" height="632" fill="none" stroke="#fff" stroke-width="8"/>
<text x="160" y="350" font-family="Inter, Liberation Sans, sans-serif" font-size="88" font-weight="700" fill="#fff" text-anchor="middle">${w}</text></svg>`
  await sharp(Buffer.from(svg))
    .webp({ quality: 70 })
    .toFile(join(files, `width-${w}.webp`))
}
