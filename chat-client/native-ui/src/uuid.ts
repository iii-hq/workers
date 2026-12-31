export function newId(): string {
  const digit = (n: number) => ((Math.random() * n) | 0).toString(16)
  const some = (count: number) => Array.from({ length: count }, () => digit(16)).join('')
  return `${some(8)}-${some(4)}-4${some(3)}-${['8', '9', 'a', 'b'][(Math.random() * 4) | 0]}${some(3)}-${some(12)}`
}
