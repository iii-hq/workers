/**
 * What the compiler puts after a widget's own code: its component, as the app
 * mounts one. In a conversation it is the message `main`, as a worker's own
 * message is (catalogue 10); a cell of the Dashboard mounts the widget `main`,
 * and the Context and a page mount the page `root` with `{ place, width? }`.
 */
import {
  defineApp,
  defineMessage,
  defineWidget,
  type JSX,
  iii as sdk,
  useMessage,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { catchError, createComponent } from 'solid-js'
import { CALL, iii } from './iii'

const PLACES = ['message', 'context', 'dashboard', 'page'] as const
/** Where a widget is drawn. */
export type Place = (typeof PLACES)[number]

/** What the component gets. */
export interface MainProps {
  readonly place: Place
  /** How wide it is, in dp. Reactive. */
  width(): number
}

/** What `cockpit::widgets::write` was told of it. */
export interface About {
  title: string
  /** The widget in words, for who can't see it. */
  text?: string
  /** The catalogue that its pieces need, by the compiler: an app of an older one doesn't run it. */
  catalog: number
}

export function show(main: unknown, about: About): void {
  if (typeof main !== 'function') throw new Error('The default export of a widget is its component, a function.')
  const draw = main as (props: MainProps) => JSX.Element
  defineApp({
    catalog: about.catalog,
    pages: {
      root: ({ params }) => {
        const place = PLACES.find((known) => known === params.place) ?? 'page'
        const width = Number(params.width)
        return createComponent(draw, { place, width: () => (width > 0 ? width : iii.env.width) })
      },
    },
    messages: [
      defineMessage({
        id: 'main',
        // A message hangs on functions of its own worker, and this is the one
        // that these scripts have. The app mounts it where the widget was
        // written, with one call that says nothing.
        of: [CALL],
        // Whether a call needs a touch is the broker's to say, by the function.
        reads: [CALL],
        params: () => ({}),
        text: () => about.text || about.title,
        view: () => {
          const { width } = useMessage()
          // A message whose view fails leaves its words and goes on. This one
          // is the whole of the script: the app stops it, keeps the last
          // picture, and tells the agent.
          return catchError(
            () => createComponent(draw, { place: 'message', width }),
            (error) => sdk.reportError(error, { fatal: true }),
          ) as JSX.Element
        },
      }),
    ],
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
