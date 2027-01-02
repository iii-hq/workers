// Resolves when the page has stopped changing for `still` ms, or after `patience` ms. An app draws itself once it has
// its result, in steps nobody announces. In a world of its own, like ready.js. What is drawn in a canvas or a shadow
// root is no change of the document and isn't seen: `wait_ms` is for those.
async (still, patience) => {
  await new Promise((done) => {
    let timer
    const over = () => {
      seen.disconnect()
      clearTimeout(timer)
      clearTimeout(end)
      done()
    }
    const again = () => {
      clearTimeout(timer)
      timer = setTimeout(over, still)
    }
    const seen = new MutationObserver(again)
    const end = setTimeout(over, patience)
    seen.observe(document, { subtree: true, childList: true, attributes: true, characterData: true })
    again()
  })
}
