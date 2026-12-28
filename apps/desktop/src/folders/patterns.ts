export function literalPattern(path: string) {
  return path.replace(/([?*[\]{}\\])/g, '\\$1')
}
