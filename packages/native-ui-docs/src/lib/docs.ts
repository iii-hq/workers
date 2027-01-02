/**
 * Every page of the site, and each one's Markdown: what `<slug>.md`, llms.txt and llms-full.txt serve, and
 * (but for the title) what the HTML page draws.
 */

import {
  CHILDREN_AS_TEXT,
  catalog,
  eventArgs,
  eventSpec,
  GROUPS,
  groupOf,
  handlerName,
  type PropSpec,
  SUMMARY,
  sinceOf,
  slotProp,
  slugOf,
  type TypeSpec,
  tsDefault,
  tsType,
  WEB_MISSING,
} from './catalog'
import {
  API_MD,
  DASHBOARDS_MD,
  dashboardMd,
  EXAMPLES_MD,
  HOME_MD,
  OVERVIEW_MD,
  PLAYGROUND_MD,
  WORKERS_MD,
} from './content'
import { DASHBOARDS, dashboardOf } from './dashboards'
import { exampleById, examplesOf } from './examples'
import { NOTES } from './notes'
import { SITE_URL } from './site'

export type PageKind =
  | 'home'
  | 'dashboards'
  | 'dashboard'
  | 'workers'
  | 'playground'
  | 'overview'
  | 'catalog'
  | 'api'
  | 'protocol'
  | 'icons'
  | 'examples'
  | 'component'

export interface DocPage {
  /** The page's path under the base path ('' for the overview); its Markdown is `<mdSlug>.md`. */
  slug: string
  mdSlug: string
  title: string
  description: string
  kind: PageKind
  type?: TypeSpec
}

/** The pages to look at. */
const SHOW: DocPage[] = [
  {
    slug: '',
    mdSlug: 'index',
    title: 'native-ui',
    description: 'Screens for iii: the components, dashboards and workers that are drawn with them, and a playground.',
    kind: 'home',
  },
  {
    slug: 'dashboards',
    mdSlug: 'dashboards',
    title: 'Dashboards',
    description: `${DASHBOARDS.length} whole screens that run, each with its source: agents, a coffee shop, a match, a rocket.`,
    kind: 'dashboards',
  },
  ...DASHBOARDS.map((d) => ({
    slug: `dashboards/${d.id}`,
    mdSlug: `dashboard-${d.id}`,
    title: d.name,
    description: d.line,
    kind: 'dashboard' as const,
  })),
  {
    slug: 'workers',
    mdSlug: 'workers',
    title: 'Workers',
    description: 'The screens our own workers ship, running over a made-up company, with every call they make.',
    kind: 'workers',
  },
  {
    slug: 'playground',
    mdSlug: 'playground',
    title: 'Playground',
    description: 'Ask for a screen: an agent builds it in your browser, on your own key.',
    kind: 'playground',
  },
]

const GUIDES: DocPage[] = [
  {
    slug: 'start',
    mdSlug: 'start',
    title: 'Getting started',
    description: 'What native-ui is, a quick start, defineApp and the catalogue versions.',
    kind: 'overview',
  },
  {
    slug: 'catalog',
    mdSlug: 'catalog',
    title: 'Catalogue',
    description: `All ${catalog.types.length} components at a glance: what each looks like, its tag, the catalogue that added it, its main props and its events.`,
    kind: 'catalog',
  },
  {
    slug: 'api',
    mdSlug: 'api',
    title: 'The iii API',
    description:
      'Calls and observers, navigation, toasts and dialogs, the Chat, the microphone, storage, the environment, links and files.',
    kind: 'api',
  },
  {
    slug: 'examples',
    mdSlug: 'examples',
    title: 'Examples',
    description: 'Whole screens: a dashboard, a board, a chat and a settings form.',
    kind: 'examples',
  },
  {
    slug: 'icons',
    mdSlug: 'icons',
    title: 'Icons',
    description: `The ${catalog.icons.names.length} icons (Iconly Bold) a host of catalogue ${catalog.catalogVersion} bundles.`,
    kind: 'icons',
  },
  {
    slug: 'protocol',
    mdSlug: 'protocol',
    title: 'Protocol and catalogue',
    description: 'The wire: encoding, ops, events, requests, env, limits, value types, enums and common props.',
    kind: 'protocol',
  },
]

export const COMPONENT_PAGES: DocPage[] = catalog.types.map((t) => ({
  slug: slugOf(t.name),
  mdSlug: slugOf(t.name),
  title: t.name,
  description: SUMMARY[t.name] ?? '',
  kind: 'component',
  type: t,
}))

export const PAGES: DocPage[] = [...SHOW, ...GUIDES, ...COMPONENT_PAGES]

/** The pages to read, in the navigation's order: the guides, then the components by group. */
const READING: DocPage[] = [
  ...GUIDES,
  ...GROUPS.flatMap((g) => g.types.map((t) => COMPONENT_PAGES.find((p) => p.title === t) as DocPage)),
]

/** Every page in the navigation's order. */
export const NAV_PAGES: DocPage[] = [...SHOW, ...READING]

/** The page before and after `page` among those to read. */
export function neighbours(page: DocPage): { prev?: DocPage; next?: DocPage } {
  const i = READING.findIndex((p) => p.slug === page.slug)
  return { prev: i > 0 ? READING[i - 1] : undefined, next: READING[i + 1] }
}

/** A page's path on the site (under the base path for links outside next/link). */
export function hrefOf(page: DocPage): string {
  return `/${page.slug}`
}

export const pageBySlug = new Map(PAGES.map((p) => [p.slug, p]))
export const pageByMdSlug = new Map(PAGES.map((p) => [p.mdSlug, p]))

export function guide(kind: Exclude<PageKind, 'component' | 'dashboard'>): DocPage {
  const p = [...SHOW, ...GUIDES].find((g) => g.kind === kind)
  if (!p) throw new Error(`no ${kind} page`)
  return p
}

// ── Markdown helpers ─────────────────────────────────────────────────────────

/** A table cell: one line, pipes escaped. */
function cell(text: string): string {
  return text.replace(/\n+/g, ' ').replace(/\|/g, '\\|')
}

function code(text: string): string {
  return text.includes('`') ? `\`\` ${text} \`\`` : `\`${text}\``
}

function table(head: string[], rows: string[][]): string {
  return [
    `| ${head.join(' | ')} |`,
    `| ${head.map(() => '---').join(' | ')} |`,
    ...rows.map((r) => `| ${r.map(cell).join(' | ')} |`),
  ].join('\n')
}

/** Site links (`/chart`) made absolute, for Markdown read away from the site. */
export function absolutize(md: string): string {
  return md.replace(/\]\(\/([^)]*)\)/g, (_, rest: string) => `](${SITE_URL}/${rest})`)
}

/** ```example blocks replaced by the example's title, description and source. */
export function inlineExamples(md: string): string {
  return md.replace(/```example\n([\w-]+)\n```/g, (_, id: string) => {
    const ex = exampleById(id)
    if (!ex) return ''
    return `### ${ex.title}\n\n${ex.description}\n\n\`\`\`tsx\n${ex.source.trimEnd()}\n\`\`\``
  })
}

// ── Component pages ──────────────────────────────────────────────────────────

function propRow(type: TypeSpec, p: PropSpec): string[] {
  const since = sinceOf(`${type.name}.${p.name}`)
  const doc = [p.doc ?? '', since > 1 ? `(catalogue ${since})` : ''].filter(Boolean).join(' ')
  return [code(p.name), code(tsType(p, type.name)), tsDefault(p) === '—' ? '—' : code(tsDefault(p)), doc]
}

/** The Markdown of a component page, without its title (the HTML draws a header of its own). */
export function componentBody(type: TypeSpec): string {
  const since = sinceOf(type.name)
  const group = groupOf(type.name)
  const out: string[] = []
  out.push(
    `**Since catalogue ${since}** · ${group.title} · type tag ${type.tag}${
      type.consoleUi ? ` · console-ui \`${type.consoleUi}\`` : ''
    }`,
  )
  const exs = examplesOf(type.name)
  if (exs.length) {
    out.push('## Examples')
    for (const ex of exs) out.push(`\`\`\`example\n${ex.id}\n\`\`\``)
  }
  out.push('## Props')
  if (type.props.length) {
    out.push(
      table(
        ['Prop', 'Type', 'Default', 'Description'],
        type.props.map((p) => propRow(type, p)),
      ),
    )
  } else out.push(`${type.name} has only the common props.`)
  const text = CHILDREN_AS_TEXT[type.name]
  if (text) out.push(`The JSX children become its \`${text}\`: \`<${type.name}>…</${type.name}>\`.`)
  out.push(
    'Every component also takes the [common props](/protocol#common-props): `visible`, `testTag`, `a11yLabel`, `weight`, `width`, `height` (-1 fills), `padding`, `alignSelf`, and `ref` (the anchor of `iii.ui.actionMenu`, the target of `iii.ui.focus`).',
  )
  out.push('## Events')
  if (type.events.length) {
    out.push(
      table(
        ['Handler', 'Arguments', 'When'],
        type.events.map((e) => {
          const args = eventArgs(type.name, e)
          const s = sinceOf(`${type.name}.${handlerName(e, type)}`)
          return [
            code(handlerName(e, type)),
            args.length ? args.map(code).join(', ') : '—',
            `${eventSpec(e)?.doc ?? ''}${s > 1 ? ` (catalogue ${s})` : ''}`,
          ]
        }),
      ),
    )
    out.push(
      'A handler subscribes the node: the host sends only the events a node subscribed. Inside a List template, a handler gets the item first.',
    )
  } else out.push(`${type.name} sends no events.`)
  if (type.slots.length) {
    out.push('## Slots')
    out.push(
      table(
        ['Slot', 'Prop', 'Holds'],
        type.slots.map((s) => [
          code(s.name),
          code(slotProp(s)),
          s.template ? 'One template node, drawn once per item' : s.many ? 'Any number of nodes' : 'One node',
        ]),
      ),
    )
  }
  const notes = NOTES[type.name]
  if (notes) out.push(`## Notes\n\n${notes.trim()}`)
  return out.join('\n\n')
}

// ── Protocol ─────────────────────────────────────────────────────────────────

export function protocolBody(): string {
  const p = catalog.protocol
  const out: string[] = []
  out.push(
    `The reference of the catalogue (version ${catalog.catalogVersion}) and of the wire between a bundle and its host. ${catalog.doc.split('. ')[0]}. The schema itself is [catalog.json](/catalog.json); an app never writes this protocol by hand, the SDK does.`,
  )
  out.push(`## Encoding\n\n${catalog.encoding.doc}`)
  out.push(
    `## Features\n\n${catalog.features.map((f) => `- ${code(f)}`).join('\n')}\n\nThe host's \`init\` lists the features it has; the app's \`ready\` lists the ones it uses.`,
  )
  const fields = (f: [string, string][]) => f.map(([n, t]) => `${n}: ${t}`).join(', ')
  out.push('## VM to host')
  out.push(
    table(
      ['Code', 'Entry', 'Fields', 'Notes'],
      p.vmToHost.map((o) => [String(o.code), code(o.name), fields(o.fields), o.doc ?? '']),
    ),
  )
  out.push('## Host to VM')
  out.push(
    table(
      ['Code', 'Entry', 'Fields', 'Notes'],
      p.hostToVm.map((o) => [String(o.code), code(o.name), fields(o.fields), o.doc ?? '']),
    ),
  )
  out.push('## Requests')
  out.push(
    'A request is a `request` entry with an id, a method and its arguments; the host answers with a `response` (ok, or an error with a code).',
  )
  out.push(
    table(
      ['Method', 'Name', 'Arguments', 'Result', 'Notes'],
      p.requests.map((r) => [
        String(r.method),
        code(r.name),
        Object.entries(r.args)
          .map(([k, v]) => `${k}: ${v}`)
          .join(', ') || '—',
        r.result,
        r.doc ?? '',
      ]),
    ),
  )
  out.push(`## Error codes\n\n${p.errorCodes.map(code).join(', ')}${p.errorDoc ? `\n\n${p.errorDoc}` : ''}`)
  out.push('## Events')
  out.push(
    table(
      ['Tag', 'Event', 'Handler', 'Arguments', 'When'],
      catalog.events.map((e) => [
        String(e.tag),
        code(e.name),
        code(handlerName(e.name)),
        e.args.length ? e.args.map(code).join(', ') : '—',
        e.doc ?? '',
      ]),
    ),
  )
  out.push('## Env')
  out.push(
    table(
      ['Key', 'Values'],
      Object.entries(p.env).map(([k, v]) => [code(k), typeof v === 'string' ? v : JSON.stringify(v)]),
    ),
  )
  out.push('## Common props')
  out.push(
    `Every type takes these (tags 1 to ${catalog.firstTypePropTag - 1}; a type's own props start at tag ${catalog.firstTypePropTag}).`,
  )
  out.push(
    table(
      ['Tag', 'Prop', 'Type', 'Default', 'Description'],
      catalog.commonProps.map((c) => [String(c.tag), code(c.name), code(tsType(c)), tsDefault(c), c.doc ?? '']),
    ),
  )
  out.push(`## Bindings\n\n${catalog.binding.doc}`)
  out.push('## Value types')
  out.push(
    table(
      ['Type', 'On the wire'],
      Object.entries(catalog.valueTypes).map(([k, v]) => [code(k), v]),
    ),
  )
  out.push('## Enums')
  out.push(
    `On the wire an enum is its index; in TSX, its name.\n\n${table(
      ['Enum', 'Values (index order)'],
      Object.entries(catalog.enums).map(([k, v]) => [code(k), v.map(code).join(', ')]),
    )}`,
  )
  out.push('## Limits')
  out.push(
    table(
      ['Limit', 'Value'],
      Object.entries(catalog.limits).map(([k, v]) => [code(k), v.toLocaleString('en-US')]),
    ),
  )
  out.push(`## RemoteScreen wire\n\n${String(catalog.remoteScreen.doc ?? '')}`)
  out.push('## Types')
  out.push(
    table(
      ['Tag', 'Type', 'Since'],
      catalog.types.map((t) => [String(t.tag), `[${t.name}](/${slugOf(t.name)})`, String(sinceOf(t.name))]),
    ),
  )
  return out.join('\n\n')
}

// ── Icons ────────────────────────────────────────────────────────────────────

/** What the icons page says above the grid. */
export function iconsIntro(): string {
  return `${catalog.icons.doc}\n\nAn \`icon\` prop takes one of these kebab-case names (\`ICONS\` and the type \`KnownIcon\` in the SDK). Another name draws a neutral square and logs once.`
}

export function iconsBody(): string {
  return `${iconsIntro()}\n\n${catalog.icons.names.map((n) => `- \`${n}\``).join('\n')}`
}

// ── The catalogue ───────────────────────────────────────────────────────────

/** What the catalogue page says above its cards. */
export function catalogIntro(): string {
  return `Every component of catalogue ${catalog.catalogVersion}. A component is the same everywhere: Jetpack Compose on Android, SwiftUI on iPhone and iPad, GPUI on the desktop. The cards are drawn by the web port of the app's components; it doesn't draw ${WEB_MISSING.slice(0, -1).join(', ')} and ${WEB_MISSING.at(-1)} yet, and their cards say so: the iii app does. Pick one for its page: every prop, event and slot, and its examples.`
}

/** The catalogue as Markdown: by group, each component with its tag, the catalogue that added it and what it is for. */
export function catalogBody(): string {
  const groups = GROUPS.map((g) => {
    const rows = g.types.map((name) => {
      const t = catalog.types.find((x) => x.name === name) as TypeSpec
      return [`[${name}](/${slugOf(name)})`, String(t.tag), String(sinceOf(name)), SUMMARY[name] ?? '']
    })
    return `## ${g.title}\n\n${table(['Component', 'Tag', 'Catalogue', 'What it is'], rows)}`
  })
  return `${catalogIntro()}\n\n${groups.join('\n\n')}`
}

// ── The Markdown of a page ───────────────────────────────────────────────────

/** A page's body as the HTML draws it (```example blocks become previews). */
export function pageBody(page: DocPage): string {
  switch (page.kind) {
    case 'home':
      return HOME_MD
    case 'dashboards':
      return DASHBOARDS_MD
    case 'dashboard': {
      const d = dashboardOf(page.slug.slice('dashboards/'.length))
      return d ? dashboardMd(d) : ''
    }
    case 'workers':
      return WORKERS_MD
    case 'playground':
      return PLAYGROUND_MD
    case 'overview':
      return OVERVIEW_MD
    case 'catalog':
      return catalogBody()
    case 'api':
      return API_MD
    case 'examples':
      return EXAMPLES_MD
    case 'protocol':
      return protocolBody()
    case 'icons':
      return iconsBody()
    case 'component':
      return componentBody(page.type as TypeSpec)
  }
}

/** A page as Markdown for agents: its title, its body with the examples' sources, absolute links. */
export function pageMarkdown(page: DocPage): string {
  const url = page.slug ? `${SITE_URL}/${page.slug}` : SITE_URL
  const title = page.kind === 'component' ? `${page.title}` : page.title
  const head = `# ${title}\n\n> ${page.description}\n\nSource: ${url}\n`
  return `${absolutize(inlineExamples(`${head}\n${pageBody(page)}`)).trimEnd()}\n`
}
