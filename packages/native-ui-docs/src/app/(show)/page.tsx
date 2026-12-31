import { AskBox } from '@/components/ask-box'
import { CodeBlock } from '@/components/code-block'
import { CopyButton } from '@/components/copy-button'
import { Doors } from '@/components/doors'
import { Figure } from '@/components/figure'
import { ProgressBar, type Stop } from '@/components/progress-bar'
import { Section } from '@/components/section'
import { SiteLink } from '@/components/site-link'
import { Wall } from '@/components/wall'
import { WindowStage } from '@/components/window-stage'
import { WordStage } from '@/components/word-stage'
import { WorkerRow } from '@/components/worker-row'
import { catalog } from '@/lib/catalog'
import { bundleOf, DASHBOARDS } from '@/lib/dashboards'
import { guide } from '@/lib/docs'
import { exampleById } from '@/lib/examples'
import { metadataOf } from '@/lib/metadata'
import { BASE_PATH } from '@/lib/site'
import { WORKERS } from '@/lib/workers'

const page = guide('home')

export const metadata = metadataOf(page)

const STOPS: Stop[] = [
  { id: 'hello', title: 'Welcome', hue: 'orange' },
  { id: 'components', title: 'Components', hue: 'purple' },
  { id: 'dashboards', title: 'Dashboards', hue: 'blue' },
  { id: 'workers', title: 'Workers', hue: 'pink' },
  { id: 'sizes', title: 'Every size', hue: 'cyan' },
  { id: 'playground', title: 'Playground', hue: 'green' },
  { id: 'start', title: 'Your first screen', hue: 'teal' },
]

const INSTALL = 'pnpm add @iii-dev/native-ui'

const APP = `import { Button, Column, createSignal, defineApp, Page, Text } from '@iii-dev/native-ui'

function Counter() {
  const [count, setCount] = createSignal(0)
  return (
    <Page title="Demo">
      <Column gap={12} padding={16}>
        <Text role="title">Count {count()}</Text>
        <Button kind="primary" onPress={() => setCount(count() + 1)}>
          Add
        </Button>
      </Column>
    </Page>
  )
}

defineApp({ pages: { root: Counter } })`

export default function Home() {
  const words = DASHBOARDS.filter((d) => d.word).map((d) => {
    const Icon = d.icon
    return {
      id: d.id,
      word: d.word as string,
      name: d.name,
      hue: d.hue,
      line: d.line,
      bundle: bundleOf(d),
      icon: <Icon size={26} aria-hidden />,
    }
  })
  return (
    <div className="has-bar">
      <Doors components={catalog.types.length} dashboards={DASHBOARDS.length} workers={WORKERS.length} />

      <Section
        id="components"
        title="Pick a part"
        lead={`${catalog.types.length} components, and a screen is made of nothing else. The app draws each one with what the device has: Compose on Android, SwiftUI on Apple, GPUI on the desktop.`}
      >
        <Wall />
      </Section>

      <section className="sec" id="dashboards" aria-labelledby="dashboards-title">
        <WordStage words={words} id="dashboards-title" />
      </section>

      <Section
        id="workers"
        title="Wake a worker"
        lead="These are the screens our own workers ship, not pictures of them. Each one runs over a made-up company, and you can see every call it makes."
      >
        <WorkerRow />
      </Section>

      <Section
        id="sizes"
        className="sec-field h-cyan"
        title="Pull the edge"
        lead="It is one source. The window says how wide it is, and the screen lays itself out again."
      >
        <WindowStage bundle={exampleById('dash-coffee')?.bundle ?? ''} />
      </Section>

      <Section
        id="playground"
        title="Say what you want to see"
        lead="An agent writes the screen, compiles it, runs it and fixes what broke, all of it in this tab."
      >
        <AskBox />
      </Section>

      <Section
        id="start"
        className="sec-last"
        title="Make your first screen"
        lead="Three small steps, next to the code your worker already has."
      >
        <ol className="steps">
          <li className="step h-teal">
            <h3>Write it</h3>
            <p>TSX with signals. What changes is redrawn, and only that.</p>
            <p className="step-install">
              <code>{INSTALL}</code>
              <CopyButton text={INSTALL} />
            </p>
            <CodeBlock code={APP} language="tsx" title="src/app.tsx" />
          </li>
          <li className="step h-cyan">
            <h3>Build it</h3>
            <p>One file, checked for size and run once before it leaves your machine.</p>
            <CodeBlock
              code={`import { buildNativeUi } from '@iii-dev/native-ui/build'\n\nawait buildNativeUi({\n  entry: 'src/app.tsx',\n  outfile: 'dist/native.js',\n  ns: 'demo',\n})`}
              language="js"
              title="build.mjs"
            />
            <Figure className="step-fig" />
            <Figure className="step-fig step-fig-two" delay={0.8} />
          </li>
          <li className="step h-indigo">
            <h3>Open it</h3>
            <p>The worker serves the file. The iii app lists it, and it opens on the phone in your hand.</p>
            <SiteLink className="btn btn-on" href="/start">
              Read the guide
            </SiteLink>
            <span className="step-crowd" aria-hidden>
              {[0.42, 0.78, 0.58, 1, 0.5].map((h, i) => (
                <Figure key={h} stem={`${h * 62}%`} asleep={i === 4} delay={i * 0.6} />
              ))}
            </span>
          </li>
        </ol>
        <p className="for-agents">
          An agent reads this site too: every page has a Markdown twin, listed in{' '}
          <a href={`${BASE_PATH}/llms.txt`}>llms.txt</a>. The whole catalogue is in{' '}
          <a href={`${BASE_PATH}/catalog.json`}>catalog.json</a>.
        </p>
      </Section>
      <ProgressBar stops={STOPS} end={{ title: 'Read the guide', href: `${BASE_PATH}/start` }} />
    </div>
  )
}
