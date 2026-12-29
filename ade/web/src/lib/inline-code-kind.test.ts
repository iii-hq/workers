import { describe, expect, it } from 'vitest'
import {
  inlineCodeKind,
  inlineFileIcon,
  inlineFileIconSvg,
} from './inline-code-kind'

describe('inlineCodeKind', () => {
  it('links a bare web address', () => {
    expect(inlineCodeKind('http://127.0.0.1:3111/link-shortener')).toEqual({
      kind: 'url',
      href: 'http://127.0.0.1:3111/link-shortener',
    })
    expect(inlineCodeKind('https://example.com/a?b=1#c')).toMatchObject({
      kind: 'url',
    })
    expect(inlineCodeKind('curl https://example.com')).toEqual({ kind: 'code' })
    expect(inlineCodeKind('ftp://example.com')).toEqual({ kind: 'code' })
  })

  it('marks file names with their language', () => {
    expect(inlineFileIcon('style.css')).toBe('css')
    expect(inlineFileIcon('src/App.tsx')).toBe('react_ts')
    expect(inlineFileIcon('index.d.ts')).toBe('typescript-def')
    expect(inlineFileIcon('main.rs')).toBe('rust')
    expect(inlineFileIcon('Cargo.toml')).toBe('toml')
    expect(inlineFileIcon('package.json')).toBe('nodejs')
    expect(inlineFileIcon('Dockerfile')).toBe('docker')
    expect(inlineFileIcon('logs/app.log')).toBe('log')
  })

  it('marks the files an agent hands over as results', () => {
    for (const [name, icon] of [
      ['data/orders.csv', 'table'],
      ['orders.tsv', 'table'],
      ['stall.xlsx', 'table'],
      ['plan.docx', 'word'],
      ['talk.pptx', 'powerpoint'],
      ['notes.txt', 'document'],
      ['sales.ipynb', 'python'],
      ['orchard.epub', 'document'],
      ['docs/flow.mmd', 'image'],
      ['docs/flow.mermaid', 'image'],
    ]) {
      expect(inlineCodeKind(name)).toEqual({ kind: 'file', icon })
      expect(inlineFileIconSvg(icon)).not.toBeNull()
    }
  })

  it('leaves code that only looks like a file name alone', () => {
    for (const text of [
      'editor.doc',
      'view.state.doc',
      'rows[0].doc',
      '_view.doc',
      'd3.csv',
      'spark.read.csv',
      'df.write.tsv',
      'rows[0].csv',
    ])
      expect(inlineFileIcon(text)).toBeNull()
    expect(inlineFileIcon('plans/orchard.doc')).toBe('word')
    for (const text of ['.csv', '.txt', '.ipynb', '.ts'])
      expect(inlineFileIcon(text)).toBeNull()
    for (const text of [
      '.gitignore',
      '.eslintrc.json',
      '.bashrc',
      '.bash_profile',
      '.profile',
      '.zshenv',
      '.zlogin',
      '.dockerignore',
      '.tool-versions',
      'data/.csv',
    ])
      expect(inlineFileIcon(text)).not.toBeNull()
    expect(inlineFileIcon('console.log')).toBeNull()
    expect(inlineFileIcon('res.json')).toBeNull()
    expect(inlineFileIcon('event.key')).toBeNull()
    expect(inlineFileIcon('foo.bar()')).toBeNull()
    expect(inlineFileIcon('v1.2.3')).toBeNull()
    expect(inlineFileIcon('npm run dev')).toBeNull()
    expect(inlineFileIcon('useState')).toBeNull()
    expect(inlineCodeKind('browser::navigate')).toEqual({ kind: 'code' })
  })

  it('knows a file by its line, range or column', () => {
    for (const text of [
      'src/webhooks/retry.ts:47-51',
      'src/webhooks/retry.ts:47–51',
      'retry.ts:47',
      '/repo/retry.ts:47:5',
      'retry.ts#L47',
      'retry.ts#L47-L51',
    ]) {
      expect(inlineCodeKind(text)).toEqual({ kind: 'file', icon: 'typescript' })
    }
    expect(inlineCodeKind('Dockerfile:3')).toEqual({
      kind: 'file',
      icon: 'docker',
    })
    for (const text of [
      'main.rs:120',
      'main.rs:1500',
      'main.py:22',
      'README.md:80',
      'turn_loop.rs:10178',
      'my.app/main.ts:3',
      'install.sh:12',
      'src/main.rs:4430',
      'main.rs:8080-8090',
      'package.json:12',
      'src/data.json:12',
      '.github/ci.yml:8080',
      './run.sh:8080',
      '/repo/src/main.rs:3000',
      '/run.sh:8080',
    ]) {
      expect(inlineCodeKind(text).kind).toBe('file')
    }
  })

  it('leaves what only ends like a line alone', () => {
    for (const text of [
      'localhost:3000',
      '127.0.0.1:3111',
      'node:20',
      'ghcr.io/acme/app:1',
      'ghcr.io/acme/node.js:20',
      'example.sh:8080',
      'docs.rs:443',
      'git@host.sh:22',
      'mcp.example.py:8000',
      'postgres.db:5432',
      'api.my-postgres.db:5432',
      'res.json:200',
      'event.key:13',
      'retry.ts:0',
      'retry.ts:',
      'retry.ts:4:5:6',
      'retry.ts#install',
      'foo.bar():3',
      ':47',
    ]) {
      expect(inlineCodeKind(text)).toEqual({ kind: 'code' })
    }
  })

  it('knows a folder by its last slash, or by where it lies', () => {
    for (const text of [
      'src/webhooks/',
      './src/',
      '../lib/',
      '/srv/repo/src/',
      '.github/workflows/',
      'app/[slug]/',
      'packages/ui.v2/',
      '/home/ana/orchard',
      '/tmp/orchard/src',
    ]) {
      expect(inlineCodeKind(text)).toEqual({ kind: 'folder' })
    }
    for (const text of [
      '/',
      './',
      '../../',
      '~/orchard/',
      '@acme/',
      '/api/users',
      '/api/users/',
      '/workers',
      '/workers/',
      '/abc/',
      '/[a-z]+/',
      's/foo/bar/',
      '2026/12/',
      'github.com/acme/app/',
      'docs.rs/tokio/',
      'localhost/a/',
      '192.168.1.1/admin/',
      '[a-z]+/',
      'tr/a-z/A-Z/',
      '24.12.2026/',
      '2026-12/',
      '/usr/bin/env',
      '/opt/homebrew/bin/node',
      '/data/users',
      '/media/upload',
      'and/or',
      '/home',
      'src//a/',
      'a b/',
      'http://x/',
    ]) {
      expect(inlineCodeKind(text).kind).not.toBe('folder')
    }
    expect(inlineCodeKind('/home/ana/Dockerfile').kind).toBe('file')
    expect(inlineCodeKind('/home/ana/a.ts').kind).toBe('file')
  })
})
