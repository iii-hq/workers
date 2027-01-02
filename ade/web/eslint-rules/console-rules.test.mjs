import tsParser from '@typescript-eslint/parser'
import { Linter } from 'eslint'
import { expect, it } from 'vitest'
import design from '../eslint.config.mjs'
import config from '../eslint.rules.config.mjs'

/** The rules that report `code`, without their prefix. */
const reported = (code, rules = config[0]) =>
  new Linter()
    .verify(code, { ...rules, files: ['**/*.tsx'], ignores: [] }, 'a.tsx')
    .map(({ ruleId, message }) => ruleId?.replace('console/', '') ?? message)

const component = (effect) => `
  function A({ value }) {
    const [shown, setShown] = useState(value)
    const [, dispatch] = useReducer(reduce, null)
    ${effect}
    return shown
  }`

it.each([
  'useEffect(() => setShown(value), [value])',
  'useEffect(() => { setShown(value); dispatch(null) }, [value])',
  'React.useLayoutEffect(() => { if (!value) return; const next = value + 1; setShown(next) })',
  'useEffect(function () { if (value) setShown(1); else { setShown(2) } })',
  'useEffect(() => { value && setShown(1) }, [value])',
  'useEffect(() => { const { width, ...rest } = value; setShown(width) }, [value])',
  'useEffect(() => { const { location: { name = 1 } } = value; setShown(name) }, [value])',
  'const [, setOpen] = React.useState(0); useEffect(() => setOpen(value), [value])',
])('an effect that only copies state: %s', (effect) => {
  expect(reported(component(effect))).toEqual(['no-copied-state'])
})

it.each([
  // Something outside React decides when, or is kept in step.
  'useEffect(() => { const off = watch(() => setShown(1)); return off }, [])',
  'useEffect(() => { load().then(setShown) }, [])',
  'useEffect(() => { document.title = value; setShown(value) }, [value])',
  'useEffect(() => { ref.current = value }, [value])',
  'useEffect(() => {}, [])',
  'useEffect(() => { if (value) return }, [value])',
  'useEffect(() => setOther(value), [value])',
  'useEffect(read, [])',
  'useEffect(() => store.setShown(value), [value])',
  'useEffect(() => { const setShown = value.show; setShown(1) }, [value])',
  // The browser says it, and only once it is drawn.
  'useLayoutEffect(() => { setShown(ref.current.scrollHeight) }, [value])',
  'useLayoutEffect(() => { const box = ref.current?.getBoundingClientRect(); setShown(box.width) })',
  'useLayoutEffect(() => { if (el) setShown(el.getBoundingClientRect().width) }, [el])',
  'useLayoutEffect(() => { setShown(el.offsetTop) }, [el])',
  'useLayoutEffect(() => { const { scrollHeight } = el; setShown(scrollHeight) }, [el])',
  'useLayoutEffect(() => { const { body: { scrollHeight } } = value; setShown(scrollHeight) }, [value])',
  'useEffect(() => { const { width = window.innerWidth } = value; setShown(width) }, [value])',
  'useEffect(() => { setShown(localStorage.getItem("a")) }, [])',
  'useEffect(() => { if (window.matchMedia(value).matches) setShown(1) }, [value])',
])('an effect that does something else: %s', (effect) => {
  expect(reported(component(effect))).toEqual([])
})

it('takes no native tooltip, but a name for what is embedded', () => {
  expect(reported('<span title="x" />')).toEqual(['no-native-tooltip'])
  expect(reported('<button title={label}>x</button>')).toHaveLength(1)
  expect(reported('<iframe title="x" />')).toEqual([])
  expect(reported('<Section title="x" />')).toEqual([])
})

it('wants a reason for whatever is switched off', () => {
  const off = '// eslint-disable-next-line console/no-native-tooltip'
  expect(reported(`${off}\n<a title="x" />`)).toEqual(['suppression-reason'])
  expect(reported(`${off} -- a plain page\n<a title="x" />`)).toEqual([])
  expect(reported('// @ts-expect-error\nf()')).toEqual(['suppression-reason'])
  expect(reported('// @ts-expect-error: no types\nf()')).toEqual([])
})

it('keeps the design check quiet about our disable comments', () => {
  const code =
    '// eslint-disable-next-line console/no-copied-state -- why\nexport const a = 1'
  const { plugins, linterOptions } = design[0]
  const others = { linterOptions, languageOptions: { parser: tsParser } }
  expect(reported(code, { ...others, plugins })).toEqual([])
  expect(reported(code, others)).toHaveLength(1)
})
