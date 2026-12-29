import tsParser from '@typescript-eslint/parser'
import { RuleTester } from 'eslint'
import { afterAll, describe, it } from 'vitest'
import rule from './no-untranslated-copy.mjs'

Object.assign(RuleTester, { afterAll, describe, it, itOnly: it.only })
const tester = new RuleTester({
  languageOptions: {
    parser: tsParser,
    parserOptions: { ecmaFeatures: { jsx: true } },
  },
})
const reported = (code, errors = 1) => ({ code, errors })

tester.run('no-untranslated-copy', rule, {
  valid: [
    // Translated.
    '<T>Open the settings</T>',
    '<p>{gt`Open the settings`}</p>',
    '<Row label={gt`Tab limit`} />',
    "const rows = [{ id: 'a', label: msg('Tab limit') }]",
    // Not a text: code, ids, classes, addresses, names, numbers.
    '<code>pnpm install</code>',
    '<kbd>Enter</kbd>',
    "const keys = [{ label: 'Shift + Enter' }]",
    // biome-ignore lint/suspicious/noTemplateCurlyInString: code to check
    "const keys = { label: `${mac ? 'Cmd' : 'Ctrl'} + Enter` }",
    '<p>{name}</p>',
    '<p>·</p>',
    '<img alt="" />',
    '<Row label="iii" title="GitHub" />',
    '<Row label="shell::exec" />',
    '<a title="https://example.com/a b">{x}</a>',
    '<div className="flex Items-center" />',
    "const variants = { label: 'text-sm font-medium' }",
    "new TimeoutError({ message: 'The call took too long' })",
    "function kind(): 'Open' | 'Closed' { return 'Open' }",
    "function css() { return 'color: red' }",
    "const kind = (): 'Open' | 'Closed' => 'Open'",
    "const className = 'Flex items-center'",
    'const label = gt`Tab limit`',
    'document.title = name',
    '<Row label="/clear" title="#general" />',
  ],
  invalid: [
    reported('<p>Open the settings</p>'),
    reported('<p>Hello {name}, welcome back</p>', 2),
    reported('<Button aria-label="Close this panel" />'),
    reported("<Row title={open ? 'Hide details' : 'Show details'} />", 2),
    reported("<p>{error ?? 'Something went wrong'}</p>"),
    // biome-ignore lint/suspicious/noTemplateCurlyInString: code to check
    reported('<Row label={`Edit ${name}`} />'),
    reported("const rows = [{ id: 'a', label: 'Tab limit' }]"),
    reported("setError('Not saved')"),
    reported("function text() { return 'Not saved yet' }"),
    reported("function Row({ emptyLabel = 'No results' }) {}"),
    reported('<code>The whole sentence is here.</code>'),
    reported("const label = kind ? 'Date format' : 'Time format'", 2),
    reported("const EMPTY_TITLE = 'Nothing here yet'"),
    reported("const words = (n) => n ? 'Not saved' : ''"),
    reported("<Row label={'Edit this ' + name} />"),
    reported("toast.error('Not saved')"),
    reported('<Button>Go</Button>'),
    // Keys that are words too, and sentences that start like a path.
    reported('<Button aria-label="Delete">Home</Button>', 2),
    reported('<p>/clear starts a new chat</p>'),
    reported('<p># of open tabs</p>'),
    reported("document.title = 'Not saved'"),
    reported("row.textContent = 'Not saved'"),
  ],
})
