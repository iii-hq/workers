import { createPrefStore } from '@iii-workers/editor-prefs'
import { isFilledIn, whyNot } from './allowed'

/**
 * CSS a person typed in for this device.
 *
 * It reaches only the parts of the page that carry `data-own-css`, and their
 * insides: the text of replies and messages, the list of chats, the text in
 * the composer. Anything else is out of reach because nobody marked it, so a
 * new card, dialog or worker page is safe without knowing about this file.
 * What may be set there is in `allowed.ts`.
 *
 * It comes from the settings and nowhere else: no theme, file, function or
 * worker carries CSS. What is stored is checked again each time it is used.
 */
export interface OwnCssPrefs {
  on: boolean
  css: string
}

export const OWN_CSS_KEY = 'iii-own-css'
export const MAX_OWN_CSS = 20_000
const MAX_RULES = 300
const MAX_SELECTOR = 500

/** The parts of the page it reaches, by the value of `data-own-css`. */
export const OWN_CSS_PLACES = {
  reply: 'the text of a reply',
  message: 'the text of your messages',
  sidebar: 'the list of chats',
  composer: 'the text you are writing',
} as const

export type OwnCssPlace = keyof typeof OWN_CSS_PLACES

const store = createPrefStore<OwnCssPrefs>({
  key: OWN_CSS_KEY,
  event: 'iii:own-css',
  defaults: { on: false, css: '' },
  parse: ({ on, css }) => ({
    on: on === true,
    css: typeof css === 'string' && css.length <= MAX_OWN_CSS ? css : '',
  }),
})

export const readOwnCss = store.read
export const writeOwnCss = store.write
export const useOwnCss = store.use

/** Whether the browser keeps it for the next opening. */
export function ownCssIsKept(): boolean {
  try {
    const kept = JSON.parse(localStorage.getItem(OWN_CSS_KEY) ?? '{}')
    return (kept.css ?? '') === store.read().css
  } catch {
    return false
  }
}

export interface CheckedCss {
  /** What works, in no scope yet: what the person marked `!important`,
   *  everything else, and what passes on to the words inside. */
  first: string
  rules: string
  passedOn: string
  /** How many rules work, at least in part. */
  count: number
  /** What was left out, and why. */
  leftOut: string[]
}

/**
 * Where a decision is made: calls with their approvals, and dialogs. Such a
 * part stands beside marked text, never in it. One that has to go inside, say
 * a card in a reply, needs to be on this list; `data-own-css-off` puts it
 * there. `own-css.test.ts` counts the marks, so a new one is looked at.
 */
const DECISIONS =
  '.function-call-surface, dialog, [role="dialog"], [role="alertdialog"], [data-own-css-off]'

/**
 * The console's colours by name, swapped for a plain colour while the browser
 * reads the text: a shorthand with a variable in it has no parts to check.
 */
function withStandIns(css: string) {
  const names: string[] = []
  const text = css.replace(
    /var\(\s*(--color-[\w-]+)\s*\)/g,
    (whole, name: string) => {
      const known = names.indexOf(name)
      if (known < 0 && names.length > 255) return whole
      const at = known < 0 ? names.push(name) - 1 : known
      return `rgb(251, 1, ${at})`
    },
  )
  const back = (value: string) =>
    value.replace(/rgb\(251, 1, (\d+)\)/g, (whole, at: string) =>
      names[Number(at)] ? `var(${names[Number(at)]})` : whole,
    )
  return { text, back }
}

/** The boxes between a marked part and its words, one in a message and two
 *  in a reply; the inner one sets the colour. */
const BOXES = ':scope > div, :scope > [data-assistant-stream-surface] > div'
/** The rows in the list of chats. */
const ROWS = '.iii-ui-tree-item'

/** What passes on to the words inside. The console sets these on each
 *  paragraph, list, heading and row, which would stop them there. Code keeps
 *  its own. */
const PASSED_ON: Record<string, string> = {
  color: `${BOXES}, ${ROWS}, p, ul, ol, h1, h2, h3, h4, blockquote, strong, em, a, .chat-prose-link`,
  'font-family': `${ROWS}, p, ul, ol, h1, h2, h3, h4`,
  'font-size': `${ROWS}, p, ul, ol`,
  'line-height': 'p, ul, ol',
  'letter-spacing': 'p, ul, ol',
}

/** The parts of a list of selectors: commas in brackets or quotes are none. */
function listed(selector: string): string[] {
  const parts = ['']
  let depth = 0
  let quote = ''
  for (const sign of selector) {
    if (quote) {
      if (sign === quote) quote = ''
    } else if (sign === '"' || sign === "'") quote = sign
    else if (sign === '(' || sign === '[') depth += 1
    else if (sign === ')' || sign === ']') depth -= 1
    if (sign === ',' && depth === 0 && !quote) parts.push('')
    else parts[parts.length - 1] += sign
  }
  return parts.map((part) => part.trim())
}

/**
 * A selector for use in `@scope`, where one like `[data-own-css="reply"] h2`
 * would only be looked for below the marked part, never from it on. `words`
 * takes what is inside instead of the part itself.
 */
function inScope(selector: string, words = ''): string {
  return listed(selector)
    .flatMap((part) => {
      const [, base, pseudo = ''] =
        /^(.*?)(::[a-z-]+(?:\([^)]*\))?(?::[a-z-]+)*)?$/i.exec(part) ?? []
      if (base === undefined || (words && pseudo)) return []
      const found = `:is(${base || '*'})${pseudo}${words && ` :where(${words})`}`
      return [`:scope${found}`, `:scope ${found}`]
    })
    .join(',')
}

/** The name the person wrote, for a part of it: `border` for its colours. */
const shorthandOf = (property: string) =>
  /^(border-image|background|border|outline|text-decoration)/.exec(
    property,
  )?.[0] ?? property

/**
 * The page's own parser reads the text, so what is checked is what would be
 * drawn. A sheet made this way loads nothing: `@import` is dropped, and an
 * address is only followed once a sheet is on the page, which this one never
 * is.
 *
 * What is kept wins over the console's own rules, which are more specific
 * than anything one would type: every part of it is important. Among those an
 * earlier layer beats a later one, and what is in none is weakest: first what
 * the person marked so, then the other rules, then what passes on.
 */
export function checkOwnCss(css: string): CheckedCss {
  const { text, back } = withStandIns(css.slice(0, MAX_OWN_CSS))
  const sheet = new CSSStyleSheet()
  sheet.replaceSync(text)
  const leftOut = new Set<string>()
  const checked = { first: '', rules: '', passedOn: '', count: 0 }

  const style = (rule: CSSStyleRule) => {
    const selector = rule.selectorText
    if (/[{}\\]/.test(selector) || selector.length > MAX_SELECTOR) {
      leftOut.add(`${selector.slice(0, 60)}: a selector too long or too odd`)
      return
    }
    if (rule.cssRules?.length) {
      leftOut.add(`rules inside ${selector}: write them on their own`)
    }
    let first = ''
    let rules = ''
    for (const property of Array.from(rule.style)) {
      const value = rule.style.getPropertyValue(property)
      const why = whyNot(property, value)
      if (why && isFilledIn(property, value)) continue
      if (why) {
        const name = value ? property : shorthandOf(property)
        leftOut.add(`${name} in ${selector}: ${why}`)
        continue
      }
      const kept = `${property}:${back(value)} !important;`
      if (rule.style.getPropertyPriority(property)) first += kept
      else rules += kept
      const words = PASSED_ON[property]
      if (words) {
        const inside = inScope(selector, words)
        if (inside)
          checked.passedOn += `${inside}{${property}:inherit !important}`
      }
    }
    if (!first && !rules) return
    checked.count += 1
    const scoped = inScope(selector)
    checked.rules += rules && `${scoped}{${rules}}`
    checked.first += first && `${scoped}{${first}}`
  }

  for (const [at, rule] of Array.from(sheet.cssRules).entries()) {
    if (at >= MAX_RULES) {
      leftOut.add(`everything after ${MAX_RULES} rules`)
      break
    }
    if ('selectorText' in rule && 'style' in rule) {
      style(rule as CSSStyleRule)
    } else {
      const name = rule.cssText.split(/[{;]/)[0].trim().slice(0, 60)
      leftOut.add(`${name}: can't be used here`)
    }
  }
  return { ...checked, leftOut: [...leftOut] }
}

/** Only a browser that knows `@scope` can keep the rules in their places. */
export const canUseOwnCss = (): boolean =>
  typeof window !== 'undefined' &&
  'CSSScopeRule' in window &&
  'adoptedStyleSheets' in document

/** The rules in their places, or `null` where there is nothing to draw. */
export function ownCssSheet(css: string): CSSStyleSheet | null {
  const { first, rules, passedOn, count } = checkOwnCss(css)
  if (count === 0) return null
  const sheet = new CSSStyleSheet()
  sheet.replaceSync(
    `@scope ([data-own-css]:not(:is(${DECISIONS}) *)) to (${DECISIONS}) {@layer{${first}}@layer{${rules}}${passedOn}}`,
  )
  // One scope and nothing beside it, or a rule got out of its braces.
  const [only, ...more] = Array.from(sheet.cssRules)
  return more.length === 0 && only instanceof CSSScopeRule ? sheet : null
}

let drawn: CSSStyleSheet | null = null

export function applyOwnCss({ on, css }: OwnCssPrefs): void {
  if (!canUseOwnCss()) return
  const others = document.adoptedStyleSheets.filter((one) => one !== drawn)
  drawn = on && css ? ownCssSheet(css) : null
  document.adoptedStyleSheets = drawn ? [...others, drawn] : others
}

/** Draw what is stored and follow it, here and from another tab. */
export function startOwnCss(): () => void {
  const apply = () => applyOwnCss(readOwnCss())
  apply()
  return store.subscribe(apply)
}
