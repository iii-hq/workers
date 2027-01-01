/**
 * Holds the names shared parts write as `data-iii-part` to their list in
 * `@iii-dev/console-ui/part-names`: styles written for one version have to
 * work with every later one.
 */
import { createHash } from 'node:crypto'
import { globSync, readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import {
  mustShowNames,
  partNames,
  partNamesVersion,
  partVersions,
} from '@iii-dev/console-ui/part-names'
import { createElement } from 'react'
import { describe, expect, it } from 'vitest'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { part } from './parts'

const src = fileURLToPath(new URL('..', import.meta.url))
const source = globSync('**/*.tsx', { cwd: src })
  .filter((file) => !/\.(test|stories)\.tsx$/.test(file))
  .map((file) => readFileSync(`${src}/${file}`, 'utf8'))
  .join('\n')

const written = (pattern: RegExp) =>
  [...new Set([...source.matchAll(pattern)].map((match) => match[1]))].sort()

describe('names of shared parts', () => {
  it('are all in the list, and every name in the list is written somewhere', () => {
    expect(written(/(?:\bpart\(\s*'|data-iii-part=")([^'"]+)/g)).toEqual(
      [...partNames].sort(),
    )
    const marks = written(/data-iii-must-show="([^"]+)"/g)
    expect(marks).not.toHaveLength(0)
    for (const what of marks) expect(mustShowNames).toContain(what)
  })

  it('are only added: a name and the version it came in stay', () => {
    const first = partNames.filter((name) => partVersions[name] === 1)
    const digest = createHash('sha256').update(first.sort().join('\n'))
    // Version 1 is published. A new name gets the next version instead.
    expect(digest.digest('hex').slice(0, 16)).toBe('05c865aa1fd3bb64')
    expect(Math.max(...Object.values(partVersions))).toBe(partNamesVersion)
  })

  it('leave a trigger drawn as another part to that part', () => {
    expect(part('menu.trigger')).toEqual({ 'data-iii-part': 'menu.trigger' })
    expect(part('menu.trigger', createElement(Button))).toBeUndefined()
    expect(part('menu.trigger', createElement('span'))).toBeDefined()
    expect(part('menu.trigger', createElement(Pressable))).toBeDefined()
  })
})
