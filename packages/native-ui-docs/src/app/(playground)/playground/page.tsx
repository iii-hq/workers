import { Playground } from '@/components/playground/playground'
import { Section } from '@/components/section'
import { guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'
import '../../playground.css'

const page = guide('playground')

export const metadata = metadataOf(page)

export default function PlaygroundPage() {
  return (
    <Playground>
      <Section
        id="how"
        className="sec-last"
        title="What runs in the tab"
        lead="All of it. Open the network panel while it works: what you write goes to one address, your provider’s."
      >
        <ol className="parts">
          <li className="h-orange">
            <h3>The loop</h3>
            <p>
              The turn loop of our harness, brought to TypeScript for this page. The real one is a Rust worker on an iii
              engine, with a queue, approvals and sub-agents, and it doesn’t run in a browser.
            </p>
          </li>
          <li className="h-blue">
            <h3>The compiler</h3>
            <p>The same transform buildNativeUi uses, in a Web Worker that can reach no network at all.</p>
          </li>
          <li className="h-green">
            <h3>The check</h3>
            <p>
              The app runs once in QuickJS, compiled to WebAssembly: the kind of VM a phone runs it in. What it throws
              goes back to the model.
            </p>
          </li>
          <li className="h-pink">
            <h3>The key</h3>
            <p>
              In this tab’s memory, until you close it. The page’s content policy blocks a request to any address but
              the three providers’, ours included.
            </p>
          </li>
        </ol>
      </Section>
    </Playground>
  )
}
