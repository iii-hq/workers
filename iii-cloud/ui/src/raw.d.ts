// Tests read the agent's skill tables as text (`import text from '…md?raw'`, bundled by vite).
declare module '*?raw' {
  const text: string
  export default text
}
