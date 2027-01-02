export function download(file: string) {
  const bytes = Uint8Array.from(atob(file), (char) => char.charCodeAt(0))
  const url = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }))
  try {
    const link = document.createElement('a')
    link.href = url
    const now = new Date()
    const day = [now.getFullYear(), now.getMonth() + 1, now.getDate()].map((n) => String(n).padStart(2, '0')).join('-')
    link.download = `my-setup-${day}.age`
    link.click()
  } finally {
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  }
}

export function readFile(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(new Error('The file could not be read.'))
    reader.onload = () => {
      const bytes = new Uint8Array(reader.result as ArrayBuffer)
      const chunks = []
      for (let i = 0; i < bytes.length; i += 8192) {
        chunks.push(String.fromCharCode(...bytes.subarray(i, i + 8192)))
      }
      resolve(btoa(chunks.join('')))
    }
    reader.readAsArrayBuffer(file)
  })
}
