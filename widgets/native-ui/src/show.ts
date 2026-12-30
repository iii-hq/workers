/**
 * What the compiler puts after a widget's own code: its component, as the app
 * mounts one. A place mounts the page `root` with `{ place, width? }`; a cell
 * of the Dashboard mounts the widget `main`.
 */
import { CATALOG_VERSION, defineApp, defineWidget, type JSX, useWidget, Widget } from '@iii-dev/native-ui'
import { createComponent } from 'solid-js'
import { iii } from './iii'

const PLACES = ['message', 'context', 'dashboard', 'page'] as const
/** Where a widget is drawn. */
export type Place = (typeof PLACES)[number]

/** What the component gets. */
export interface MainProps {
  readonly place: Place
  /** How wide it is, in dp. Reactive. */
  width(): number
}

/** What `widgets::write` was told of it. */
export interface About {
  title: string
}

export function show(main: unknown, about: About): void {
  if (typeof main !== 'function') throw new Error('The default export of a widget is its component, a function.')
  const draw = main as (props: MainProps) => JSX.Element
  defineApp({
    catalog: CATALOG_VERSION,
    pages: {
      root: ({ params }) => {
        const place = PLACES.find((known) => known === params.place) ?? 'message'
        const width = Number(params.width)
        return createComponent(draw, { place, width: () => (width > 0 ? width : iii.env.width) })
      },
    },
    widgets: {
      main: defineWidget({
        title: about.title,
        icon: 'layout-dashboard',
        sizes: ['S', 'M', 'L', 'XL'],
        view: () => {
          const { box } = useWidget()
          return createComponent(Widget, {
            get children() {
              return createComponent(draw, { place: 'dashboard', width: () => box().w })
            },
          })
        },
      }),
    },
  })
}
