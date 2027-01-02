/**
 * What the model is told before it is asked anything, and what `docs::read` answers with: both are made from
 * the catalogue and the pages of this site, so they say what the components take today. Loaded when the first
 * turn starts (it carries the examples' source).
 */

import {
  CHILDREN_AS_TEXT,
  catalog,
  eventArgs,
  handlerName,
  type PropSpec,
  SUMMARY,
  slotProp,
  type TypeSpec,
  WEB_MISSING,
} from '@/lib/catalog'
import { componentBody, inlineExamples } from '@/lib/docs'
import { exampleById } from '@/lib/examples'

/** An example whose way of doing things is worth copying. */
const MODEL_APP = 'dash-coffee'
/** What one `docs::read` page may take, characters. */
const PAGE = 16_000
/** What the prompt says of the shape of a JSON prop, characters. */
const SHAPE = 420
/** Of a Home widget, a remote browser, and pictures the worker has: none makes sense here. */
const LEFT_OUT = new Set([...WEB_MISSING, 'Widget', 'RemoteScreen', 'HtmlView', 'Canvas', 'Compare'])

const offered = catalog.types.filter((t) => !LEFT_OUT.has(t.name))

function typeWord(p: PropSpec): string {
  if (p.type === 'enum') return p.enum ?? 'string'
  return { bool: 'bool', int: 'num', float: 'num', dp: 'num', icon: 'icon', strings: 'string[]' }[p.type] ?? p.type
}

/** `Button { kind: buttonKind, icon: icon, … } onPress() onHold(phase)`: a component on a line. */
function signature(t: TypeSpec): string {
  const props = t.props.map((p) => `${p.name}: ${typeWord(p)}`)
  const events = t.events.map((e) => `${handlerName(e, t)}(${eventArgs(t.name, e).join(', ')})`)
  const slots = t.slots.map((s) => slotProp(s)).filter((s) => s !== 'children')
  return [
    `- ${t.name}${props.length ? ` { ${props.join(', ')} }` : ''}`,
    events.length ? ` ${events.join(' ')}` : '',
    slots.length ? ` slots: ${slots.join(', ')}` : '',
    CHILDREN_AS_TEXT[t.name] ? ` children: its ${CHILDREN_AS_TEXT[t.name]}` : '',
    ` | ${(SUMMARY[t.name] ?? '').replace(/^An? /, '')}`,
  ].join('')
}

/** The enums some offered component takes. */
function enums(): string {
  const used = new Set(offered.flatMap((t) => t.props.flatMap((p) => (p.enum ? [p.enum] : []))))
  return [...used].map((name) => `- ${name}: ${(catalog.enums[name] ?? []).join(' | ')}`).join('\n')
}

/** The shapes of the props that take JSON, which a type's name doesn't say. */
function shapes(): string {
  return offered
    .flatMap((t) =>
      t.props.flatMap((p) => {
        if (p.type !== 'json' || !p.doc) return []
        const doc = p.doc.replace(/^Catalogue \d+[^.]*\. /, '')
        return [`- ${t.name}.${p.name}: ${doc.length > SHAPE ? `${doc.slice(0, SHAPE)}…` : doc}`]
      }),
    )
    .join('\n')
}

let system: string | null = null

export function systemPrompt(): string {
  system ??= `You build small apps for people who describe them. Each app is one TSX file for @iii-dev/native-ui, the SDK of the iii app's native screens. The person sees it running beside this conversation as soon as you write it, on a phone (390 wide), a tablet or a computer, whichever they pick, in light or dark.

# How you work

1. Call app::write with the whole file. It is compiled and run, and the answer says what is wrong, or outlines what is on the screen.
2. Fix what it says with app::edit. Read a component's page with docs::read first when you are not sure what a prop takes; several names in one call.
3. When it runs with no problem left, say in one or two short sentences what they can do with it. Don't list the features, don't show code: they are looking at it.

Asked for a change, use app::edit on what is there. Write to the person, and every word in the app, in the language they wrote to you in. If a request is vague, decide for them; don't ask.

# What an app is

- One file. The only import is from '@iii-dev/native-ui': the components, defineApp, iii, and Solid's createSignal, createMemo, createEffect, onMount, onCleanup, batch, untrack, For, Index and Show. Switch is the toggle, not Solid's: branch with Show.
- It ends with defineApp({ catalog: 8, pages: { root: Root } }). Root returns a Page. More pages: add them to pages, open with iii.nav.push('name', params); a page component gets props.params.
- Solid, not React: a component runs once. Read signals inside JSX or in a function (\`{count()}\`, \`const total = () => …\`), never copy them to a const in the body. Lists: <For each={items()}>{(item, i) => …}</For>, where i is a function. No hooks, no key, no className, no style, no HTML.
- Text only inside Text (or Badge, Button, Markdown, Checkbox, CodeView children). Numbers become text with String(n) or a template string.
- There is no network, no DOM, no fetch, no Intl, no toLocaleString, no URL. Format numbers and money by hand. Date, Math, JSON, setTimeout and setInterval are there; clear a timer in onCleanup.
- The data is yours to make up in the file, in the shape of the real thing: proper names, uneven numbers, more than one state. Never "Item 1" or lorem ipsum. It is a demo, so nothing is saved; iii.ui.toast('…') can say what a button did, iii.ui.confirm(…) can ask.
- Props are typed: an icon is one of the names below, a hue is ${(catalog.enums.hue ?? []).join(', ')}.

# What makes it good

- One thing is the point of the screen: put it first and make it the largest (Text role="display" with a size, a Ring, a Chart, a Road). The rest is quieter.
- Every control changes something they can see at once. Give at least one thing to press, drag or pick that moves the numbers.
- Pick the component that has the shape of the thing: a Timeline for a schedule, a Meter for parts of a whole, a HeatGrid for weeks, Lanes for a board, Steps or a Spine for what comes after what, a Countdown for a deadline, a Slider for an amount. Not a stack of equal cards.
- Tiles arranges cards for each width by itself: use it for a dashboard. Otherwise a Scroll with weight={1} holding a Column with padding={16}.
- One or two hues that mean something, the same thing in the same hue everywhere. Tones (success, warning, danger) only for how something is.
- Short words. No emoji, no exclamation marks, no subtitle that repeats the title.

# The components

Every one also takes visible, weight, width, height (-1 fills), padding, alignSelf, a11yLabel, testTag.

${offered.map(signature).join('\n')}

# The shapes of the JSON props

Where a line ends in … the page of docs::read has the rest.

${shapes()}

# What the enums take

${enums()}

# Icons

${catalog.icons.names.join(' ')}

# An app to learn the manner from

\`\`\`tsx
${exampleById(MODEL_APP)?.source.trim() ?? ''}
\`\`\``
  return system
}

/** `docs::read`: a component's page with two of its examples. */
export function readDocs(name: string): string | null {
  const type = catalog.types.find((t) => t.name.toLowerCase() === name.trim().toLowerCase())
  if (!type) return null
  if (WEB_MISSING.includes(type.name)) return `# ${type.name}\n\nThis browser can't draw it: use another component.`
  let shown = 0
  const body = componentBody(type).replace(/```example\n[^\n]+\n```/g, (block) => (shown++ < 2 ? block : ''))
  const page = `# ${type.name}\n\n${SUMMARY[type.name] ?? ''}\n\n${inlineExamples(body)}`
  return page.length > PAGE ? `${page.slice(0, PAGE)}\n\n(the rest is left out)` : page
}

export const COMPONENT_NAMES = offered.map((t) => t.name)
