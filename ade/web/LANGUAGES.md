# The console in more than one language

English is what the source says. Every other language is a file in
`src/i18n/translations`; a text without a translation shows in English. No
account and no outside service is involved: the files are part of the console,
and a language's file loads when somebody chooses it. The library also
writes a cookie, `generaltranslation.locale`. The browser sends it to the
console's own host only, and the setting decides, not the cookie.

You don't need to know another language to change the console. Write the text
in English inside a translation call, run `pnpm language:files`, and commit
the files it changes.

So far only the General tab of the settings is translated. The library loads
with that tab (`pages/Configuration/tabs/GeneralTab.tsx`), and the console
starts without it. A page that is translated next needs the same: it loads on
its own, waits for `startLanguage()`, and has `<LanguageProvider>` around it.
Never import `gt-react` or `@/i18n` in something that loads at the start.

## Which call

| Where the text is | Write |
| --- | --- |
| Between tags | `<T>Open the settings</T>`, with values in `<Var>` and markup inside |
| A prop: `label`, `title`, `aria-label` | `const gt = useGT()`, then `` gt`Tab limit` `` |
| A constant outside a component | `msg('Tab limit')`, and `useMessages()` where it is shown |

Import them straight from `gt-react`; the tool that collects the texts finds
no others.

- **One sentence is one text,** with its values inside:
  `` gt`Edit project ${{ name: project.name }}` ``. Never glue one together.
- **Counts:** `` gt`${plural({ count }, { one: part`${{ count }} tab`, other: part`${{ count }} tabs` })}` ``.
  Other languages have more forms than two.
- **Short words with two meanings** get a context:
  `` gt({ context: 'button, opens a window' })`Open` ``.
- **While drawing use the hooks,** never `getLocale()` or `getMessages()`: the
  text would stand still when the language changes. No text as the default
  value of a prop either; the React Compiler skips such a component.
- **Tests, stories and the demo page** that draw such a component need
  `<LanguageProvider>` around it and `import '@/i18n/initialize'`.
- **A page that is translated** gets `lang={useShownLanguage()}`, and so do its
  dialogs and dropdown lists, so that a screen reader picks the right voice. `<html>` stays English until most of
  the console isn't.

## What stays English

What a person or an agent wrote, everything that goes to an agent, code,
commands, paths, function ids, names of products, and what a worker or the
engine sent. Translate the sentence around it and pass it in as a value.

## The check

`pnpm lint:new` compares your branch with where it left `main` and reports a
text without a translation call (`console/no-untranslated-copy`). Texts from
before stay quiet until somebody translates them. CI warns about the same.
It counts per file, so a new text beside an old one you translated in the same
file goes unnoticed. It doesn't see a text in a list either, or under a name
that doesn't say it is one, such as `{ open: 'Open the settings' }`.
A text that has to stay English and is reported all the same:
`// eslint-disable-next-line console/no-untranslated-copy -- why`.

## A new language

Add it to `locales` in `gt.config.json` and to `LANGUAGES` in
`src/i18n/language.ts`, run `pnpm language:files`, and translate the new file.
In an entry such as `["Edit project ", ["name"]]` translate the words, move the
parts as the language needs them, and keep the names.
