import { join } from 'node:path'
import tsParser from '@typescript-eslint/parser'
import { RuleTester } from 'eslint'
import { describe, it } from 'vitest'
import rule from './no-hidden-read.mjs'

RuleTester.describe = describe
RuleTester.it = it

const filename = join(import.meta.dirname, '../src/components/chat/Card.tsx')
const tester = new RuleTester({
  languageOptions: {
    parser: tsParser,
    parserOptions: { ecmaFeatures: { jsx: true } },
  },
})
const ok = (name, code) => ({ name, code, filename })
const bad = (name, code, message, count = 1) => ({
  name,
  code,
  filename,
  errors: Array.from({ length: count }, () => ({ message })),
})
const AGE = "import { shortAge } from '@/lib/short-age'\n"

tester.run('no-hidden-read', rule, {
  valid: [
    ok(
      'a live text',
      `${AGE}function Card({ at }) { return <LiveText read={() => shortAge(at)} /> }`,
    ),
    ok(
      'a time it was given',
      `${AGE}function Card({ at, now }) { return <p>{shortAge(at, now)}</p> }`,
    ),
    ok(
      'handlers and effects',
      `function Card() {
        useEffect(() => { start(Date.now()) }, [])
        return <button onClick={() => { log(Date.now()); location.reload() }} />
      }`,
    ),
    ok(
      'a start value',
      'function Card() { const [now] = useState(Date.now()); return <p>{now}</p> }',
    ),
    ok(
      'a prop that is called location',
      'function Card({ location }) { return <p>{location.name}</p> }',
    ),
    ok(
      'a store with a subscription',
      `let list = []
      export function set(next) { list = next }
      function useList() { return useSyncExternalStore(subscribe, () => list) }`,
    ),
    ok(
      'a component that is not compiled',
      "function Card() { 'use no memo'; return <p>{Date.now()}</p> }",
    ),
    ok('any other function', 'export function stamp() { return Date.now() }'),
    ok(
      'a module variable nobody changes',
      'let limit = 5\nfunction Card() { return <p>{limit}</p> }',
    ),
    ok(
      'a date from a value',
      'function Card({ at }) { return <p>{new Date(at).getDay()}</p> }',
    ),
    ok(
      'a prop, a hook result or a list item with the name of a helper',
      `${AGE}function Card({ shortAge }) {
        const { format } = useFormat()
        return <p>{shortAge(1)}{format(1)}</p>
      }
      function format() { return Date.now() }
      function List({ all }) { return <p>{all.map((format) => format(1))}</p> }`,
    ),
    ok(
      'names from around it that are not the global ones',
      `import { location } from './place'
      const performance = { now: () => 1 }
      function Card() { return <p>{location.hash}{performance.now()}</p> }`,
    ),
    ok(
      'a type with the name of a module variable',
      `let last = 1
      export function bump() { last++ }
      function Card({ v }) { return <p>{(v as { last: string }).last}</p> }`,
    ),
    ok(
      'a function whose own variable has the name of a module one',
      `let last = 1
      export function other() { let last = 0; last++; return last }
      function Card() { return <p>{last}</p> }`,
    ),
    ok(
      'a value made at its first use',
      `let format
      let list
      function one() { return (format ??= make()) }
      function two() { if (!format) format = make(); return format }
      function three() { if (list) return list; list = make(); return list }
      function Card() { return <p>{one()}{two()}{three()}</p> }`,
    ),
    ok(
      'a value only tests set',
      `let seeded
      export function seedForTests(next) { seeded = next }
      function Card() { return <p>{seeded}</p> }`,
    ),
    ok(
      'start values of a ref and a reducer, and a number for each instance',
      `let nextId = 0
      function Card() {
        const at = useRef(null)
        if (at.current === null) at.current = localStorage.getItem('a')
        const [n] = useReducer(step, Date.now())
        const id = useMemo(() => ++nextId, [])
        return <p id={id}>{n}</p>
      }`,
    ),
    ok(
      'a ref that is set where there is no test',
      `function Card({ kind, x }) {
        switch (kind) { case 'a': break; default: ref.current = x }
        for (;;) { ref.current = x; break }
        return <p />
      }`,
    ),
    ok(
      'what stays the same for as long as the page is open, and writes',
      `function Card() {
        const go = () => { location.href = '/' }
        return <a href={location.origin} onClick={go} />
      }`,
    ),
    ok(
      'functions that are named like a component or hook and are none',
      `function ParseStamp() { return Date.now() }
      async function useFixture() { return Date.now() }`,
    ),
    ok(
      'a helper that only sets the address, a hook, and an async component',
      `const go = () => { location.href = '/' }
      function useStamp() { return Date.now() }
      function Card() { const at = useStamp(); if (!at) go(); return <p>{at}</p> }
      async function Page() { return <p>{Date.now()}</p> }`,
    ),
    ok(
      'functions that call each other and read nothing',
      `function a(n) { return n ? b(n - 1) : 0 }
      function b(n) { return a(n) }
      function Card() { return <p>{a(1)}</p> }`,
    ),
    ok(
      'a default prop that is or holds a function',
      `function Card({ clock = { now: () => Date.now() }, label = (at, now = Date.now()) => now - at }) {
        return <p onClick={() => clock.now()}>{label(1, 2)}</p>
      }`,
    ),
    ok(
      'an id made once, and a promise',
      `let seq = 0
      const stamp = () => { seq += 1; return seq + '-' + Date.now() }
      const load = async () => Date.now()
      function Card({ a }) {
        const id = useMemo(() => stamp(), [])
        const later = useMemo(() => load(), [a])
        return <p id={id}>{later}</p>
      }`,
    ),
    ok(
      'the type of a module variable, and a base for a link',
      `let last = 1
      export function bump() { last++ }
      function Card({ v, u }) { return <p title={v as typeof last}>{new URL(u, location.href).host}</p> }`,
    ),
    ok(
      'a function that is handed on and not called',
      `const stamp = () => Date.now()
      const age = (at, now = Date.now()) => now - at
      function Card({ times }) {
        return <p title={[0].reduce((read) => read, stamp).name}>
          {times.filter((at) => at > 1, stamp).length}
          {Array.from(stamp, (n) => n).length}
          {times.sort((a, b) => a - b).map(age)}
        </p>
      }`,
    ),
    ok(
      'a method every object has',
      `import * as format from '@iii-dev/console-ui/format'
      function Card() { return <p>{format.toString()}</p> }`,
    ),
  ],
  invalid: [
    bad(
      'a default that only holds the clock',
      `const seconds = (now = Date.now() / 1000) => now
      const later = ({ now = 5 + Date.now() } = {}) => now
      const clock = () => Date.now()
      const called = (now = clock()) => now
      function Card() {
        return <p title={seconds(1)} id={later({ now: 1 })}>
          {seconds()}{later()}{later({})}{called()}{called(1)}
        </p>
      }`,
      /the clock/,
      4,
    ),
    bad(
      'the children, by name and inline',
      `const each = (child) => [child, Date.now()]
      function Card({ children }) {
        return <p>
          {Children.map(children, each)}
          {React.Children.map(children, (child) => [child, Date.now()])}
        </p>
      }`,
      /the clock/,
      2,
    ),
    bad(
      'a default that a named callback is not given',
      `const compare = (a, b, now = Date.now()) => Math.abs(a - now) - Math.abs(b - now)
      const each = (n, i, now = Date.now()) => now + n
      function Card({ times }) {
        return <p title={compare(1, 2, 3)}>
          {times.toSorted(compare)}{Array.from(times, each)}
        </p>
      }`,
      /the clock/,
      2,
    ),
    bad(
      'stores that compare before they are set',
      `let a = 1
      let b = 1
      let c = 1
      export function setA(next) { if (a === next) return; a = next }
      export function setB(next) { if (b !== next) b = next }
      export function setC(next) { if (c) { c = undefined } }
      function Card() { return <p>{a}{b}{c}</p> }`,
      /the module variable `[abc]`/,
      3,
    ),
    bad(
      'the clock in a filter',
      'function Card({ all }) { return <p>{all.filter((x) => x.at < Date.now()).length}</p> }',
      /reads the clock/,
    ),
    bad(
      'a default for a prop nobody has to give',
      'function Card({ at, now = Date.now() }) { return <p>{now - at}</p> }',
      /reads the clock/,
    ),
    bad(
      'a declared function of its own, and one from useCallback',
      `function Card() {
        function label() { return Date.now() }
        const other = useCallback(() => Date.now(), [])
        return <p>{label()}{other()}</p>
      }`,
      /reads the clock/,
      2,
    ),
    bad(
      'the time given, but the date format setting read all the same',
      `import { formatReplyClock } from '@/lib/turn-summary'
      function Card({ at, now }) { return <p>{formatReplyClock(at, now)}</p> }`,
      /reads the date format setting/,
    ),
    bad(
      'a namespace import, an undefined time and a helper handed over',
      `import * as ages from '@/lib/relative-age'
      import { formatRelative } from '@/lib/relative-age'
      const stamp = () => Date.now()
      function Card({ at, all }) {
        return <p>{ages.formatRelative(at)}{formatRelative(at, undefined)}{all.map(stamp)}</p>
      }`,
      /reads the clock/,
      3,
    ),
    bad(
      'the language and the texts read without a hook',
      `import { getLocale, getMessages } from 'gt-react'
      function Card({ text }) { return <p lang={getLocale()}>{getMessages()(text)}</p> }`,
      /reads the language/,
      2,
    ),
    bad(
      'functions that call each other',
      `function a(n) { return n ? b(n - 1) : Date.now() }
      function b(n) { return a(n) }
      function Card() { return <p>{b(1)}</p> }`,
      /reads the clock/,
    ),
    bad(
      'the address and storage in other words',
      `function Card() {
        const { hash } = window.location
        return <p>{hash}{sessionStorage['a']}{Date()}</p>
      }`,
      /reads (the address|browser storage|the clock)/,
      3,
    ),
    bad(
      'a ref that gets the clock where there is no test',
      `function Card({ kind }) {
        switch (kind) { default: ref.current = Date.now() }
        for (;;) { ref.current = Date.now(); break }
        return <p />
      }`,
      /reads the clock/,
      2,
    ),
    bad(
      'without a name, and with forwardRef',
      'export default memo(() => <p>{Date.now()}</p>)',
      /`This component` reads the clock/,
    ),
    bad(
      'forwardRef and performance',
      'const Card = forwardRef((props, ref) => <p ref={ref}>{performance.now()}</p>)',
      /`Card` reads the clock/,
    ),
    bad(
      'a real read next to a local variable of that name',
      `let last = 1
      export function bump() { last++ }
      function Card() { const f = () => { const last = 2; return last }; return <p onClick={f}>{last}</p> }`,
      /the module variable `last`/,
    ),
    bad(
      'the clock, by itself',
      'function Card({ at }) { return <p>{Date.now() - at}{new Date().getDay()}</p> }',
      /`Card` reads the clock while drawing.*LiveText.*useLive/,
      2,
    ),
    bad(
      'a helper that reads the clock, through a second file',
      `${AGE}function Card({ at }) { return <p>{shortAge(at)}</p> }`,
      /reads the clock.*LiveText/,
    ),
    bad(
      'the same inside a list, memo and an arrow',
      `${AGE}const Card = memo(({ all }) => all.map((at) => <p>{shortAge(at)}</p>))`,
      /`Card` reads the clock/,
    ),
    bad(
      'a hook',
      `${AGE}function useAge(at) { return useMemo(() => shortAge(at), [at]) }`,
      /`useAge` reads the clock/,
    ),
    bad(
      'a function of its own that it calls',
      'function Card() { const label = () => Date.now(); return <p>{label()}</p> }',
      /reads the clock/,
    ),
    bad(
      'the date format setting',
      `import { formatDateTime } from '@iii-dev/console-ui/format'
      function Card({ at }) { return <p>{formatDateTime(at)}</p> }`,
      /reads the date format setting.*LiveText/,
    ),
    bad(
      'the address',
      'function Card() { return <p>{window.location.hash}</p> }',
      /reads the address.*useHash/,
    ),
    bad(
      'browser storage',
      "function Card() { return <p>{localStorage.getItem('a')}</p> }",
      /reads browser storage.*useSyncExternalStore/,
    ),
    bad(
      'a module variable that changes, and a function that returns it',
      `let last = 1
      export function bump() { last++ }
      function current() { return last }
      function Card() { return <p>{last}{current()}</p> }`,
      /reads the module variable `last`.*useSyncExternalStore/,
      2,
    ),
  ],
})
