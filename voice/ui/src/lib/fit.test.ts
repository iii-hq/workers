import { describe, expect, it } from 'vitest'
import { fit } from './fit'

/** `|` is the place: what stands around it, what was heard, and how it reads after. */
const reads = (draft: string, heard: string): string => {
  const at = draft.indexOf('|')
  const before = draft.slice(0, at)
  const after = draft.slice(at + 1)
  return before + fit(heard, { before, after }) + after
}

describe('spaces', () => {
  it.each([
    ['|', 'Look at this.', 'Look at this.'],
    ['Check|', 'the log', 'Check the log'],
    ['Check |', 'the log', 'Check the log'],
    ['Check |now', 'the log', 'Check the log now'],
    ['Check| now', 'the log', 'Check the log now'],
    ['Check|, then go', 'the log', 'Check the log, then go'],
    ['Done.|', 'Next one.', 'Done. Next one.'],
    ['(|)', 'see below', '(see below)'],
    ['a (see|) b', 'below', 'a (see below) b'],
    ['open src/|', 'main', 'open src/main'],
    ['ask @|', 'someone', 'ask @someone'],
    ['He said "|"', 'yes', 'He said "yes"'],
    ['He said "yes"|', 'and left', 'He said "yes" and left'],
    ['He said| "yes"', 'loudly', 'He said loudly "yes"'],
    // A chip or a mention counts as a word.
    ['look at \uFFFC|', 'and fix it', 'look at \uFFFC and fix it'],
    ['look at |\uFFFC', 'the file', 'look at the file \uFFFC'],
    ['one\n|', 'Two.', 'one\nTwo.'],
    ['one\n|\nthree', 'Two.', 'one\nTwo.\nthree'],
    ['记录|文件', '日志', '记录日志文件'],
    ["C'est l'|", 'avion', "C'est l'avion"],
    ["the dogs'|", 'bowls', "the dogs' bowls"],
    ['the dogs’|', 'bowls', 'the dogs’ bowls'],
    ['„|“', 'Ja', '„Ja“'],
    ['„Ja“|', 'und ging', '„Ja“ und ging'],
    ['Er sagte „|“ und ging', 'ja', 'Er sagte „ja“ und ging'],
    ['He said “|”', 'yes', 'He said “yes”'],
    ['He said “yes”|', 'and left', 'He said “yes” and left'],
    ['«|»', 'Ja', '«Ja»'],
    ['Sie sagte «Ja»|', 'und ging', 'Sie sagte «Ja» und ging'],
    ['»|«', 'Ja', '»Ja«'],
    ['open the |.env', 'file', 'open the file .env'],
    ['run `|`', 'npm test', 'run `npm test`'],
    ['run `npm test`|', 'again', 'run `npm test` again'],
    ['so **|**', 'bold', 'so **bold**'],
    ['it costs $|', '50', 'it costs $50'],
    ['This is **important**|', 'and urgent.', 'This is **important** and urgent.'],
    ['an ~~old~~|', 'one', 'an ~~old~~ one'],
    ['run ``a`b``|', 'again', 'run ``a`b`` again'],
    ['Sie sagte »Ja« und »|«', 'nein', 'Sie sagte »Ja« und »nein«'],
    ["He said '|' and left", 'yes', "He said 'yes' and left"],
    ["He said 'yes'|", 'and left', "He said 'yes' and left"],
    ["It's|", 'fine', "It's fine"],
    ['src/|/index.ts', 'components', 'src/components/index.ts'],
    ['src/|.ts', 'main', 'src/main.ts'],
    ['open the|', '.env file', 'open the .env file'],
  ])('%j and %j read %j', (draft, heard, text) => {
    expect(reads(draft, heard)).toBe(text)
  })

  it('pushes no space into a word', () => {
    expect(reads('un|able', 'Believ')).toBe('unBelievable')
  })

  it('puts one space between two dictations in a row', () => {
    const one = fit('First one.', { before: '', after: '' })
    expect(one + fit('Second one.', { before: one, after: '' })).toBe('First one. Second one.')
  })
})

describe('capitals', () => {
  it.each([
    ['Please check |', 'The log.', 'Please check the log.'],
    ['Please check, |', 'And tell me.', 'Please check, and tell me.'],
    ['and then |', 'I left.', 'and then I left.'],
    ['We need |', 'Bread.', 'We need bread.'],
    ['and then |', "I'm gone.", "and then I'm gone."],
    ['call the |', 'API now.', 'call the API now.'],
    ['open the |', 'N8 page.', 'open the N8 page.'],
    ['see you on |', 'Monday.', 'see you on Monday.'],
    ['This is for Yannic. I told |', 'Yannic about it.', 'This is for Yannic. I told Yannic about it.'],
    ['ask |', 'Dr. Miller about the log.', 'ask Dr. Miller about the log.'],
    ['Done. |', 'the log is fine.', 'Done. The log is fine.'],
    ['Really? |', 'yes.', 'Really? Yes.'],
    ['one\n|', 'the log', 'one\nThe log'],
    ['- |', 'the log', '- The log'],
    ['- [ ] |', 'the log', '- [ ] The log'],
    ['2. |', 'the log', '2. The log'],
    ['## |', 'the log', '## The log'],
    ['(It works.) |', 'the log is fine', '(It works.) The log is fine'],
    ['|', 'iPhone first', 'iPhone first'],
    ['\uFFFC |', 'Look at this.', '\uFFFC Look at this.'],
    ['one\n\uFFFC \uFFFC |', 'Look at this.', 'one\n\uFFFC \uFFFC Look at this.'],
    ['Look at \uFFFC |', 'And fix it.', 'Look at \uFFFC and fix it.'],
    ['He said no. |', 'The log is fine.', 'He said no. The log is fine.'],
    ['So do I. |', 'The log is fine.', 'So do I. The log is fine.'],
    ['Ask J. |', 'Smith about the log.', 'Ask J. Smith about the log.'],
    ['Ask Dr. |', 'Miller about the log.', 'Ask Dr. Miller about the log.'],
    ['“|”', 'The server is down.', '“The server is down.”'],
    ['Done. "|"', 'The server is down.', 'Done. "The server is down."'],
    ['(|)', 'The server is down.', '(The server is down.)'],
    ['The log (|)', 'The new one', 'The log (the new one)'],
    ['Done! 🎉 |', 'The server is down.', 'Done! 🎉 The server is down.'],
    ['Nice 🎉 |', 'And thanks.', 'Nice 🎉 and thanks.'],
    ['It took 200 ms. |', 'The log is fine.', 'It took 200 ms. The log is fine.'],
    ['|', 'src/main.ts is broken', 'src/main.ts is broken'],
    ['Done. |', 'https://example.com is up', 'Done. https://example.com is up'],
  ])('%j and %j read %j', (draft, heard, text) => {
    expect(reads(draft, heard)).toBe(text)
  })

  it.each([
    ['Bitte schau dir |', 'Das Protokoll an.', 'Bitte schau dir Das Protokoll an.'],
    ['Ich habe den |', 'Hund gesehen.', 'Ich habe den Hund gesehen.'],
    ['Thomas will an |', 'Ostern kommen.', 'Thomas will an Ostern kommen.'],
    ['Login with Google |', 'Fehler beim Start.', 'Login with Google Fehler beim Start.'],
    ['Deploy is |', 'Freitag geplant.', 'Deploy is Freitag geplant.'],
    ['Ik denk dat |', 'Jan is ziek.', 'Ik denk dat Jan is ziek.'],
    ['Ik kom niet, want |', 'Jan is ziek.', 'Ik kom niet, want Jan is ziek.'],
    ['Has visto a |', 'Ana en la calle.', 'Has visto a Ana en la calle.'],
    ['Dove sono i |', 'Rossi?', 'Dove sono i Rossi?'],
    ['Il a un but, |', 'Marie aussi.', 'Il a un but, Marie aussi.'],
    ['Je crois que |', 'Marie, on y va.', 'Je crois que Marie, on y va.'],
    ['Creo que |', 'Ana no me ha visto, he ido.', 'Creo que Ana no me ha visto, he ido.'],
  ])('leaves other languages as they were written: %j', (draft, heard, text) => {
    expect(reads(draft, heard)).toBe(text)
  })

  it('leaves capitals where the language is not sure', () => {
    expect(reads('Foo bar |', 'Baz qux')).toBe('Foo bar Baz qux')
  })
})

describe('the full stop', () => {
  it.each([
    ['Check | and go home', 'The log.', 'Check the log and go home'],
    ['Check |, then go', 'the log.', 'Check the log, then go'],
    ['Check |.', 'the log.', 'Check the log.'],
    ['Check the log|', 'and go home.', 'Check the log and go home.'],
    ['Check | and go', 'the log...', 'Check the log... and go'],
    ['Take | and go', 'bread, milk, etc.', 'Take bread, milk, etc. and go'],
    ['Meet me at | and then go', '5 p.m.', 'Meet me at 5 p.m. and then go'],
    ['He works at | and likes it', 'the Acme Inc.', 'He works at the Acme Inc. and likes it'],
    ['I said | and left', 'is it done?', 'I said is it done? and left'],
    ['Ich nehme | und gehe', 'Das Brot.', 'Ich nehme Das Brot und gehe'],
    ['One. | Three.', 'Two.', 'One. Two. Three.'],
    // A question stays one: only a full stop goes, or a mark that stands there already.
    ['I asked |.', 'is it done?', 'I asked is it done?.'],
    ['They shouted |.', 'Stop!', 'They shouted stop!.'],
    ['Is it done |?', 'by today?', 'Is it done by today?'],
    ['Is it done |?', 'by today.', 'Is it done by today?'],
    ['Check |\nand go', 'the log.', 'Check the log.\nand go'],
  ])('%j and %j read %j', (draft, heard, text) => {
    expect(reads(draft, heard)).toBe(text)
  })

  it('touches only the edges of several sentences', () => {
    expect(reads('Check | and go', 'The log. The disk. The rest.')).toBe('Check the log. The disk. The rest and go')
  })
})

it('changes nothing in code', () => {
  expect(fit('The log.', { before: 'x', after: 'y', code: true })).toBe('The log.')
})

it('has nothing to say for silence', () => {
  expect(fit('  \n', { before: 'x', after: 'y' })).toBe('')
})
