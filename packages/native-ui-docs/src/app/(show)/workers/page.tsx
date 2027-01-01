import { Relay } from '@/components/relay'
import { Section } from '@/components/section'
import { WorkerRow } from '@/components/worker-row'
import { guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

const page = guide('workers')

export const metadata = metadataOf(page)

export default function Workers() {
  return (
    <>
      <Section
        id="row"
        level={1}
        className="sec-first"
        title="Wake a worker"
        lead="These are the screens our own workers ship, not pictures of them. Each one runs over a made-up company, and you can see every call it makes."
      >
        <WorkerRow />
      </Section>
      <Section
        id="relay"
        title="Then let them talk"
        lead="A worker says what happened. Whoever asked to hear it does its part, and says so in turn. Joining two of them takes one line, and some join by themselves."
        className="sec-last"
      >
        <Relay />
      </Section>
    </>
  )
}
