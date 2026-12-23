/**
 * HtmlView shows a page of HTML somebody published, in a sealed box: its own
 * script and style run, but it reaches no network, keeps nothing and sees
 * nothing of the app. A link the person presses is `onLink(href)`, and goes
 * nowhere by itself.
 */
import { defineApp, HtmlView, iii, Page } from '@iii-dev/native-ui'

const REPORT = `<!doctype html>
<meta name="viewport" content="width=device-width">
<style>
  :root { color-scheme: light dark }
  body { font: 16px system-ui; margin: 20px }
  output { font-size: 32px; font-weight: 600 }
  input { width: 100% }
</style>
<h1>What a retry costs</h1>
<p>Orders tried again for every hundred: <b id="n">5</b></p>
<input id="rate" type="range" min="0" max="30" value="5" aria-label="Retries">
<p><output id="cost"></output> a month</p>
<p><a href="https://acme.test/runs/1042">The run these numbers come from</a></p>
<script>
  const rate = document.getElementById('rate')
  const draw = () => {
    document.getElementById('n').textContent = rate.value
    document.getElementById('cost').textContent = '$' + (120 + rate.value * 14)
  }
  rate.addEventListener('input', draw)
  draw()
</script>`

function Root() {
  return (
    <Page title="HtmlView" subtitle="Published by the analyst">
      <HtmlView weight={1} label="What a retry costs" html={REPORT} onLink={(href) => void iii.openUrl(href)} />
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
