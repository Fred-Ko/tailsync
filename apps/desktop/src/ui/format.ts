export function amount(n: number) {
  const unit = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']
  const i = n > 0 ? Math.min(unit.length - 1, Math.floor(Math.log10(n) / 3)) : 0
  return (n / 1000 ** i).toLocaleString(undefined, { maximumFractionDigits: 1 }) + ' ' + unit[i]
}
export function percent(done: number, total: number) {
  return total > 0 ? (done / total) * 100 : undefined
}
export function moment(time: number, ko: boolean) {
  return new Date(time * 1000).toLocaleString(ko ? 'ko-KR' : 'en-US', {
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })
}

export function compactPath(path: string, limit = 48) {
  const characters = Array.from(path)
  if (characters.length <= limit) return path
  const prefix = Math.floor(limit / 3)
  return characters.slice(0, prefix).join('') + '…' + characters.slice(prefix + 1 - limit).join('')
}

export function relativeTime(timestamp: number, ko: boolean, now: number) {
  const age = Math.floor((now / 1000 - timestamp) / 60)
  if (age < 1) return ko ? '방금' : 'Just now'
  const format = new Intl.RelativeTimeFormat(ko ? 'ko' : 'en', { numeric: 'auto' })
  if (age < 60) return format.format(-age, 'minute')
  if (age < 1440) return format.format(-Math.floor(age / 60), 'hour')
  if (age < 10080) return format.format(-Math.floor(age / 1440), 'day')
  return moment(timestamp, ko)
}

export function fileType(name: string) {
  const extension = name.split('.').at(-1)?.toLowerCase() ?? ''
  const names: Record<string, string> = {
    ts: 'TypeScript',
    tsx: 'TypeScript',
    js: 'JavaScript',
    jsx: 'JavaScript',
    rs: 'Rust',
    md: 'Markdown',
    py: 'Python',
    html: 'HTML',
    json: 'JSON',
  }
  return names[extension] ?? extension.toUpperCase()
}
