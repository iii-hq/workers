import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import { nameFamily, nameKept } from './stored-name'

it.each([
  ['image.png', 'image.png', 'same'],
  [' image.png ', 'image.png', 'same'],
  [' image.png', ' image.png', 'same'],
  ['cafe\u0301.png', 'caf\u00e9.png', 'same'],
  ['image.png', 'image-2.png', 'numbered'],
  ['image.png', 'image-14.png', 'numbered'],
  ['cafe\u0301.png', 'caf\u00e9-2.png', 'numbered'],
  ['backup.tar.gz', 'backup-2.tar.gz', 'numbered'],
  ['v1.2 final notes', 'v1.2 final notes-2', 'numbered'],
  ['.env', '.env-2', 'numbered'],
  ['a-2.png', 'a-2-2.png', 'numbered'],
  ['Backup.TAR.zst', 'Backup-2.TAR.zst', 'numbered'],
  ['notes', 'notes-2', 'numbered'],
  ['image.png', 'image-1.png', null],
  // The number stands before the extension, nowhere else.
  ['report.final.pdf', 'report-2.final.pdf', null],
  ['image.png', 'image-02.png', null],
  ['image.png', 'image-2.jpg', null],
  ['image.png', 'image-2b.png', null],
  ['image-2.png', 'image.png', null],
])('%s is kept as %s: %s', (name, stored, kept) => {
  expect(nameKept(name, stored)).toBe(kept)
})

interface StoredName {
  name: string
  stored: string
  /** `null`: the store had to shorten it, and it is not known again. */
  kept: 'same' | 'numbered' | null
}
// What the store really makes of a name: session-manager's own test
// (`names.rs`) runs the same cases.
const cases: StoredName[] = JSON.parse(
  readFileSync(
    new URL(
      '../../../../../session-manager/tests/stored-names.json',
      import.meta.url,
    ),
    'utf8',
  ),
)
it.each(cases)('knows $name again as $stored', ({ name, stored, kept }) => {
  expect(nameKept(name, stored)).toBe(kept)
  if (kept) expect(nameFamily(stored)).toBe(nameFamily(name))
})

it('counts every number of a name to one family', () => {
  for (const name of [' image.png', 'image-2.png ', 'image-2-3.png'])
    expect(nameFamily(name)).toBe('image.png')
  expect(nameFamily('image-2b.png')).toBe('image-2b.png')
})
