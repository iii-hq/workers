import { existsSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseSync } from 'vite'
import { describe, expect, it } from 'vitest'

/*
 * Everything `main.tsx` imports directly, or through other files, is one
 * script that every visit downloads and runs before the first paint. One
 * `import` in a shared file is enough to put a whole screen back into it, and
 * nothing else fails when that happens.
 */

const src = dirname(fileURLToPath(import.meta.url))

function fileOf(specifier: string, from: string): string | null {
  const path = specifier.startsWith('@/')
    ? join(src, specifier.slice(2))
    : specifier.startsWith('.')
      ? join(dirname(from), specifier)
      : null
  if (path === null) return null
  return (
    [path, `${path}.ts`, `${path}.tsx`, `${path}/index.ts`, `${path}/index.tsx`]
      .filter((file) => existsSync(file) && statSync(file).isFile())
      .at(0) ?? null
  )
}

/** What a file imports as it starts: no types, no `import()`. */
function directImports(file: string): string[] {
  const { module } = parseSync(file, readFileSync(file, 'utf8'))
  return [
    ...module.staticImports
      .filter(
        ({ entries }) =>
          entries.length === 0 || entries.some((entry) => !entry.isType),
      )
      .map(({ moduleRequest }) => moduleRequest.value),
    ...module.staticExports.flatMap(({ entries }) =>
      entries.flatMap(({ isType, moduleRequest }) =>
        moduleRequest && !isType ? [moduleRequest.value] : [],
      ),
    ),
  ]
}

/** Each file (from `src/`) and package at startup, with the imports that lead
 *  to it. */
function startupCode(): Map<string, string[]> {
  const main = join(src, 'main.tsx')
  const found = new Map([['main.tsx', ['main.tsx']]])
  const open = [main]
  for (let file = open.pop(); file; file = open.pop()) {
    const chain = found.get(relative(src, file)) ?? []
    for (const specifier of directImports(file)) {
      const next = fileOf(specifier, file)
      const name = next ? relative(src, next) : specifier
      if (found.has(name)) continue
      found.set(name, [...chain, name])
      if (next && /\.tsx?$/.test(next)) open.push(next)
    }
  }
  return found
}

describe('the code every visit starts with', () => {
  const startup = startupCode()

  it('has the chat', () => {
    expect([...startup.keys()]).toEqual(
      expect.arrayContaining(['App.tsx', 'components/chat/ChatPanel.tsx']),
    )
  })

  it.each([
    'pages/Configuration/index.tsx',
    'pages/Configuration/Overlay.tsx',
    'pages/Workers/index.tsx',
    'pages/TracesV2/index.tsx',
    'components/onboarding/OnboardingWizard.tsx',
  ])('leaves out %s', (file) => {
    expect(existsSync(join(src, file))).toBe(true)
    expect(startup.get(file)?.join(' → ')).toBeUndefined()
  })

  it.each(['@iii-dev/traces-ui', 'yaml', 'lucide-react', 'posthog-js'])(
    'leaves out the package %s',
    (name) => {
      const found = [...startup.keys()].find(
        (key) => key === name || key.startsWith(`${name}/`),
      )
      expect(found && startup.get(found)?.join(' → ')).toBeUndefined()
    },
  )
})
