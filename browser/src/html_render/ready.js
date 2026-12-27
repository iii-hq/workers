// Resolves when the page can be drawn. It runs in a world of its own: the page can't change the functions it calls,
// but it can hide a property of `document` behind an element's name (<img name="fonts">), so those are read from the
// prototype.
async (patience) => {
  const read = (name) => Object.getOwnPropertyDescriptor(Document.prototype, name).get.call(document)
  const all = (selector) => [...Document.prototype.querySelectorAll.call(document, selector)]
  const frame = () => new Promise((done) => requestAnimationFrame(done))
  const sleep = (ms) => new Promise((done) => setTimeout(done, ms))
  const until = performance.now() + patience
  // A page that writes to itself and never ends (document.write after it loaded) is drawn as it is.
  while (read('readyState') !== 'complete' && performance.now() < until) await sleep(10)
  // One that waits to be scrolled to would never come.
  const pictures = all('img, image').filter((it) => typeof it.decode === 'function')
  for (const it of pictures) if (it.loading === 'lazy') it.loading = 'eager'
  // A font is asked for when the text that uses it is laid out.
  read('documentElement')?.getBoundingClientRect()
  const fonts = async () => {
    const set = read('fonts')
    do await set.ready
    while (set.status === 'loading')
  }
  await Promise.race([
    Promise.all([fonts(), ...pictures.map((it) => it.decode().catch(() => {}))]),
    sleep(Math.max(0, until - performance.now())),
  ])
  await frame()
  await frame()
}
