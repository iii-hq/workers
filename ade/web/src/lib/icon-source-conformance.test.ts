import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

/*
 * One icon set: packages/icons (`@iii-workers/icons`, Iconly Bold plus the
 * outline UI glyphs drawn for it). No UI in this repo imports another icon
 * library. The single exception is ade/web/src/main.tsx, which keeps
 * `lucide-react` on the console's import map only for worker pages built
 * outside this repo (the starter templates).
 */

const repo = fileURLToPath(new URL('../../../../', import.meta.url))
const FOREIGN =
  /from\s+['"](lucide-react|lucide|@tabler\/icons[\w-]*|react-icons[\w/-]*|@radix-ui\/react-icons|@heroicons\/[\w-]+|@phosphor-icons\/[\w-]+|@iconify\/[\w-]+|react-feather)['"]/

function sources(dir: string, out: string[] = []): string[] {
  if (!existsSync(dir)) return out
  for (const name of readdirSync(dir)) {
    if (name === 'node_modules' || name === 'dist' || name.startsWith('.'))
      continue
    const path = join(dir, name)
    if (statSync(path).isDirectory()) sources(path, out)
    else if (/\.(tsx?|mjs)$/.test(name)) out.push(path)
  }
  return out
}

function uiRoots(): string[] {
  const roots = [join(repo, 'ade/web/src'), join(repo, 'packages')]
  for (const name of readdirSync(repo)) {
    const ui = join(repo, name, 'ui')
    if (existsSync(ui) && statSync(ui).isDirectory()) roots.push(ui)
  }
  return roots
}

describe('Icon source conformance', () => {
  it('imports icons only from @iii-workers/icons', () => {
    const offenders: string[] = []
    for (const root of uiRoots()) {
      for (const file of sources(root)) {
        const rel = relative(repo, file)
        if (rel === 'ade/web/src/main.tsx') continue
        const match = FOREIGN.exec(readFileSync(file, 'utf8'))
        if (match) offenders.push(`${rel}: ${match[1]}`)
      }
    }
    expect(offenders).toEqual([])
  })
})
