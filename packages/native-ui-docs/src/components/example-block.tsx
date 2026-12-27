import { exampleById } from '@/lib/examples'
import { CodeBlock } from './code-block'
import { Preview } from './preview'

/** A live example: its preview (or, for what the web preview doesn't draw, a line that says so), then its source (examples/<id>.tsx, verbatim). */
export function ExampleBlock({ id }: { id: string }) {
  const ex = exampleById(id)
  if (!ex) return null
  return (
    <section className="example" aria-label={ex.title} id={`example-${ex.id}`}>
      <p className="example-description">{ex.description}</p>
      {ex.live ? (
        <Preview id={ex.id} title={ex.title} bundle={ex.bundle} height={ex.height} wide={ex.wide} widget={ex.widget} />
      ) : (
        <p className="example-native-only">
          The iii app draws this example (catalogue {ex.catalog}). The web preview doesn't draw it yet.
        </p>
      )}
      <details className="example-source" open>
        <summary>
          <span>Source</span>
          <code>examples/{ex.id}.tsx</code>
          {ex.catalog > 1 ? <span className="pill">catalog {ex.catalog}</span> : null}
        </summary>
        <CodeBlock code={ex.source} language="tsx" className="example-code" />
      </details>
    </section>
  )
}
