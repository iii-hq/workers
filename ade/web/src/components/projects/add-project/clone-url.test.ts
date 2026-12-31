import { describe, expect, it } from 'vitest'
import {
  getCloneDirectoryName,
  normalizePastedCloneUrl,
  projectFolderName,
  repositoryAddress,
  repositoryNameIn,
  repositorySearchText,
  withoutPastedLogin,
} from './clone-url'

describe('a pasted address', () => {
  it.each([
    ['acme/web', 'https://github.com/acme/web.git', 'web'],
    ['ada_acme/web', 'https://github.com/ada_acme/web.git', 'web'],
    ['https://github.com/acme/web', 'https://github.com/acme/web', 'web'],
    [
      'https://github.com/acme/web/blob/main/a.ts#L3',
      'https://github.com/acme/web',
      'web',
    ],
    [
      'https://git.example.com/a/b/web/-/merge_requests/4',
      'https://git.example.com/a/b/web',
      'web',
    ],
    // The same as the harness: owner and name, whatever page follows.
    [
      'https://github.com/acme/web/security/advisories',
      'https://github.com/acme/web',
      'web',
    ],
    [
      'https://bitbucket.org/acme/web/src/main/a.ts',
      'https://bitbucket.org/acme/web',
      'web',
    ],
    [
      'https://codeberg.org/acme/web/src/branch/main/a.ts',
      'https://codeberg.org/acme/web',
      'web',
    ],
    [
      'https://www.github.com/acme/web/tree/main/src',
      'https://www.github.com/acme/web',
      'web',
    ],
    [
      'github.com/acme/web/blob/main/a.rs',
      'https://github.com/acme/web',
      'web',
    ],
    ['https://example.com/a/b/web', 'https://example.com/a/b/web', 'web'],
    ['git@example.com:acme/web.git', 'git@example.com:acme/web.git', 'web'],
    [
      'ssh://git@example.com:22/acme/web.git',
      'ssh://git@example.com:22/acme/web.git',
      'web',
    ],
  ])('%s is a repository', (input, url, folder) => {
    expect(normalizePastedCloneUrl(input)).toBe(url)
    expect(getCloneDirectoryName(url)).toBe(folder)
  })

  it.each(['_acme/web', 'acme_/web', `${'a'.repeat(40)}/web`])(
    'is none in %s, which is no owner at GitHub',
    (input) => {
      expect(normalizePastedCloneUrl(input)).toBe(input)
    },
  )

  it.each([
    ['https://ada:key@example.com/a/b', 'https://example.com/a/b', true],
    ['https://key@example.com/a/b', 'https://example.com/a/b', true],
    ['ada:key@example.com/a/b', 'https://example.com/a/b', true],
    ['ssh://git:key@example.com/a/b', 'ssh://git@example.com/a/b', true],
    ['ssh://git@example.com/a/b', 'ssh://git@example.com/a/b', false],
    ['git@example.com:a/b', 'git@example.com:a/b', false],
    ['https://example.com/a/b?token=key', 'https://example.com/a/b', false],
    [
      'https://github.com/acme/web/blob/main/packages/@acme/ui/a.ts',
      'https://github.com/acme/web',
      false,
    ],
    [
      'https://bitbucket.org/acme/web/src/main/@acme/a.ts',
      'https://bitbucket.org/acme/web',
      false,
    ],
    [
      'https://codeberg.org/acme/web/src/branch/main/@acme/a.ts',
      'https://codeberg.org/acme/web',
      false,
    ],
    [
      'https://ada:key@github.com/acme/web/tree/main/@acme/ui',
      'https://github.com/acme/web',
      true,
    ],
  ])('%s goes without its login', (input, url, loginRemoved) => {
    expect(withoutPastedLogin(input)).toEqual({ url, loginRemoved })
  })

  it.each([
    'https://ada:k/ey@example.com/a/b',
    'ada:k/ey@example.com/a/b',
    'ada:k@ey@example.com:a/b',
  ])('%s goes nowhere', (input) => {
    expect(withoutPastedLogin(input)).toBeNull()
  })
})

describe('a service', () => {
  it.each([
    ['github', 'acme/web', 'acme/web'],
    ['github', 'https://github.com/acme/web', 'acme/web'],
    ['github', 'https://github.com/acme/web/issues/3', 'acme/web'],
    ['github', 'git@github.com:acme/web.git', 'acme/web'],
    ['github', 'github.com/acme/web', 'acme/web'],
    ['github', 'https://example.com/acme/web', null],
    ['gitlab', 'https://git.example.com/a/b/web/-/tree/main', 'a/b/web'],
    ['gitlab', 'https://github.com/acme/web', null],
    ['gitlab', 'https://bitbucket.org/acme/web', null],
    ['gitlab', 'git@codeberg.org:acme/web.git', null],
    ['gitlab', 'https://gitlab.com/acme/web', 'acme/web'],
  ])('%s is asked for %s by its name', (source, input, name) => {
    expect(repositoryNameIn(source, input)).toBe(name)
  })

  it('is asked only for what is at its own host, once that is known', () => {
    const name = (input: string) =>
      repositoryNameIn('gitlab', input, ['git.acme.test'])
    expect(name('https://git.acme.test/a/web')).toBe('a/web')
    expect(name('https://gitlab.com/a/web')).toBeNull()
    expect(name('https://git.example.com/a/web')).toBeNull()
    // Over SSH it can have another name; another service's is still refused.
    expect(name('git@ssh-git.acme.test:a/web.git')).toBe('a/web')
    expect(name('git@github.com:a/web.git')).toBeNull()
    expect(name('a/web')).toBe('a/web')
    // A group can have a dot, and groups below it.
    expect(name('acme.io/platform/web')).toBe('acme.io/platform/web')
    expect(name('git.acme.test/a/web')).toBe('a/web')
    expect(name('github.com/acme/web')).toBeNull()
    expect(name('https://www.git.acme.test/a/web')).toBe('a/web')
    expect(
      repositoryNameIn('gitlab', 'https://www.acme.test/a/web', [
        'www.acme.test',
      ]),
    ).toBe('a/web')
  })

  it.each([
    ['github', 'acme/web', 'https://github.com/acme/web.git'],
    ['github', ' acme/web.git ', 'https://github.com/acme/web.git'],
    ['github', 'acme/.github', 'https://github.com/acme/.github.git'],
    ['github', 'github.com/acme/web', 'https://github.com/acme/web'],
    [
      'github',
      'https://ada:key@github.com/acme/web/tree/main',
      'https://github.com/acme/web',
    ],
    ['github', 'git@github.com:acme/web.git', 'git@github.com:acme/web.git'],
    ['gitlab', 'acme/web', 'https://gitlab.com/acme/web.git'],
    ['gitlab', 'acme/team/web', 'https://gitlab.com/acme/team/web.git'],
    ['gitlab', 'gitlab.com/acme/team/web', 'https://gitlab.com/acme/team/web'],
    // Not at the public host: the address says where.
    [
      'gitlab',
      'https://git.example.com/acme/team/web/-/tree/main',
      'https://git.example.com/acme/team/web',
    ],
    ['bitbucket', 'acme/web', 'https://bitbucket.org/acme/web.git'],
  ])('%s without its worker has %s at %s', (source, input, address) => {
    expect(repositoryAddress(source, input)).toBe(address)
  })

  it.each([
    ['github', 'web'],
    ['github', 'acme/'],
    ['github', 'acme/team/web'],
    ['github', '../web'],
    ['github', 'web shop/a'],
    ['github', 'https://example.com/acme/web'],
    // Half an address, or a path.
    ['github', 'github.com/acme'],
    ['github', '/srv/web'],
    ['gitlab', 'gitlab.com/acme'],
    ['gitlab', 'git.example.com/acme'],
    // A server or a group with a dot: only the whole address can say.
    ['gitlab', 'acme.io/platform/web'],
    ['gitlab', 'acme/../web'],
    ['gitlab', 'https://github.com/acme/web'],
    // Nobody knows where these are.
    ['forgejo', 'acme/web'],
  ])('%s without its worker has no address for %s', (source, input) => {
    expect(repositoryAddress(source, input)).toBeNull()
  })

  it.each([
    ['web shop', 'web shop'],
    ['acme/web', 'acme/web'],
    ['https://github.com/acme/web', 'acme/web'],
    ['https://ada:key@github.com/acme/web', 'acme/web'],
    ['https://ada:key', null],
    ['https://ada:k/ey@github.com/acme/web', null],
    ['ada:key', null],
    ['ada:k/ey', null],
    ['ada@example', null],
    ['https://', null],
  ])('%s is searched for as words, not addresses', (input, words) => {
    expect(repositorySearchText('github', input)).toBe(words)
  })
})

it.each([
  ['https://github.com/acme/web.git', 'web'],
  // One with a dot in front would be hidden.
  ['https://github.com/acme/.github', 'github'],
  ['https://github.com/acme/...', 'repository'],
])('the folder of %s is %s, as the harness calls it', (url, folder) => {
  expect(projectFolderName(url)).toBe(folder)
})
