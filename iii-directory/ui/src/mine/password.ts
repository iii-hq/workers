// Sixteen distinct symbols, four random bits each. Seven groups give 112 bits.
const alphabet = 'ACDEFHJKMNPW3479'
export function suggestPassword() {
  const random = crypto.getRandomValues(new Uint8Array(28))
  return (
    Array.from(random, (byte) => alphabet[byte & 15])
      .join('')
      .match(/.{4}/g)
      ?.join('-') ?? ''
  )
}
