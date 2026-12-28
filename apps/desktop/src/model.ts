import type { Policy, Data, Status, Folder, ShareDecision } from './contracts'
import { englishCount } from './language'
export type {
  Policy,
  Data,
  Status,
  Folder,
  Peer,
  ShareDecision,
  Device,
  Review,
  Comparison,
  Version,
  ShareRequest,
} from './contracts'
const DEFAULT_PORT = 7445

export function remotePort(data: Data, id?: string) {
  if (id) {
    for (const folder of data.settings.folders) {
      const peer = folder.peers.find((peer) => peer.id === id)
      if (peer) return peer.port
    }
  }
  return DEFAULT_PORT
}

export function isValidPort(port: number) {
  return Number.isInteger(port) && port >= 1 && port <= 65535
}

export const defaults: Policy = {
  auto_eco: false,
  review_deletions: true,
  profile: 'performance',
  mode: 'two-way',
  paused: false,
  ignore: ['.DS_Store', 'Thumbs.db', 'desktop.ini'],
  history_mib: 10240,
  reserve_mib: 256,
  bandwidth_kib: 0,
}
export type Rate = { up: number; down: number }
export function bytes(value: number) {
  let index = 0
  while (value >= 1024 && index < 4) {
    index++
    value /= 1024
  }
  return (
    value.toLocaleString(undefined, { maximumFractionDigits: index ? 1 : 0 }) +
    ' ' +
    ['B', 'KiB', 'MiB', 'GiB', 'TiB'][index]
  )
}
export function sample(previous: Data | undefined, data: Data, ms: number): Rate {
  const previousByName = new Map(previous?.states.map((s) => [s.name, s]))
  const speed = (field: 'sent' | 'received') =>
    data.states.reduce((sum, f) => {
      const old = previousByName.get(f.name)
      return sum + (old && ms > 0 ? (Math.max(0, f[field] - old[field]) * 1000) / ms : 0)
    }, 0)
  return { up: speed('sent'), down: speed('received') }
}
export type T = (ko: string, en: string) => string
export function progressText(s: Status, t: T) {
  if (s.scanning)
    return t(
      `항목 ${s.summary.scanned}개 검사`,
      `${englishCount(s.summary.scanned, 'item')} scanned`,
    )
  if (s.active && s.completed)
    return t(`항목 ${s.completed}개 처리`, `${englishCount(s.completed, 'item')} processed`)
  return ''
}

export function statusInterval(data?: Data) {
  return data?.states.some((s) => s.active || s.scanning) ? 100 : 1000
}

export function stateText(
  t: T,
  f: Folder,
  s: Status,
  data: Data,
  onlineIds?: ReadonlySet<string>,
): [string, string] {
  if (data.settings.paused || f.policy.paused) return [t('일시 정지', 'Paused'), 'gray']
  if (s.error || s.summary.review) return [t('검토 필요', 'Review'), 'orange']
  if (s.scanning) return [t('검사 중', 'Scanning'), 'blue']
  if (s.summary.conflicts) return [t('충돌', 'Conflict'), 'orange']
  const decision = shareState(s)
  if (decision) return [decisionLabel(decision, t), 'orange']
  if (!f.peers.length) return [t('공유 대기', 'Unpaired'), 'gray']
  if (s.active) return [t('전송 중', 'Syncing'), 'blue']
  if (data.error || Object.values(s.peers).some((p) => p.error))
    return [t('연결 대기', 'Retrying'), 'orange']
  if (s.summary.pending) return [t('대기 중', 'Queued'), 'blue']
  const online = onlineIds ?? onlineDeviceIds(data)
  if (f.peers.some((p) => !online.has(p.id))) return [t('오프라인', 'Offline'), 'gray']
  return [t('최신 상태', 'Up to date'), 'green']
}

export type Tab = 'folders' | 'devices'
export type View = 'requests' | 'home' | 'settings' | 'traffic' | 'history' | 'network' | 'identity'
export type Editor = {
  port?: number
  folder?: Folder
  device?: string
  page?: 'general' | 'share' | 'exclude'
}
export function totals(data: Data) {
  return data.states.reduce(
    (sum, s) => {
      for (const k of ['files', 'pending', 'conflicts', 'bytes'] as const) sum[k] += s.summary[k]
      sum.active += s.active
      if (s.summary.review || s.error) sum.review++
      if (s.scanning) sum.scanning++
      if (Object.values(s.peers).some((p) => p.error)) sum.retrying++
      return sum
    },
    {
      files: 0,
      bytes: 0,
      pending: 0,
      conflicts: 0,
      active: 0,
      review: 0,
      scanning: 0,
      retrying: 0,
    },
  )
}
export type Totals = ReturnType<typeof totals>

export function overview(data: Data, t: T, offline: boolean) {
  const stats = totals(data)
  return { data, offline, stats, state: hubState(t, data, offline, stats) }
}

export type Overview = ReturnType<typeof overview>

export function hubState(t: T, data: Data, offline: boolean, stats = totals(data)) {
  if (offline) return { label: t('엔진 중지', 'Stopped'), tone: 'red', view: 'network' } as const
  if (stats.review)
    return { label: t('검토 필요', 'Review'), tone: 'orange', view: 'folders' } as const
  if (data.settings.inbox?.length)
    return {
      label: t('받은 요청', 'Requests') + ' ' + data.settings.inbox.length,
      tone: 'orange',
      view: 'requests',
    } as const
  if (stats.conflicts)
    return { label: t('충돌', 'Conflicts'), tone: 'red', view: 'conflicts' } as const
  if (data.settings.paused)
    return { label: t('일시 정지', 'Paused'), tone: 'orange', view: 'folders' } as const
  if (data.error || data.network.BackendState !== 'Running')
    return { label: t('오프라인', 'Offline'), tone: 'gray', view: 'network' } as const
  if (stats.active)
    return { label: t('동기화 중', 'Syncing'), tone: 'green', view: 'traffic' } as const
  if (stats.scanning)
    return { label: t('검사 중', 'Scanning'), tone: 'blue', view: 'traffic' } as const
  const waiting = data.states.map(shareState).find(Boolean)
  if (waiting) return { label: decisionLabel(waiting, t), tone: 'orange', view: 'folders' } as const
  if (stats.retrying)
    return { label: t('연결 대기', 'Retrying'), tone: 'orange', view: 'folders' } as const
  if (stats.pending)
    return { label: t('대기 중', 'Queued'), tone: 'blue', view: 'traffic' } as const
  return { label: t('준비됨', 'Ready'), tone: 'green', view: 'network' } as const
}
export function onlineDeviceIds(data: Data) {
  return new Set(
    Object.values(data.network.Peer ?? {})
      .filter((d) => d.Online)
      .map((d) => d.ID),
  )
}
export function sharesByDevice(folders: Folder[]) {
  const counts = new Map<string, number>()
  for (const folder of folders)
    for (const peer of folder.peers) counts.set(peer.id, (counts.get(peer.id) ?? 0) + 1)
  return counts
}
export function sortedDevices(data: Data) {
  return Object.values(data.network.Peer ?? {}).sort(
    (a, b) => Number(b.Online) - Number(a.Online) || a.HostName.localeCompare(b.HostName),
  )
}
export function fingerprintLines(id: string) {
  return (
    id
      .match(/.{1,32}/g)
      ?.map((line) => line.match(/.{1,8}/g)?.join(' '))
      .join('\n') ?? id
  )
}

export function indexLabel(data: Data, t: T, sum = totals(data)) {
  const folders = data.settings.folders
  const paused = folders.filter((f) => f.policy.paused).length
  const allPaused = data.settings.paused || (folders.length > 0 && paused === folders.length)
  if (allPaused || paused > 0 || data.states.some((s) => s.error)) {
    const count = t(`${folders.length}개 폴더`, englishCount(folders.length, 'folder'))
    return allPaused ? count + ' · ' + t('일시 정지', 'Paused') : count
  }
  return (
    t(`${sum.files.toLocaleString()}개 파일`, englishCount(sum.files, 'file')) +
    ' · ' +
    bytes(sum.bytes)
  )
}
export function versionKind(kind: string, t: T) {
  const names: Record<string, string> = {
    replace: t('교체', 'Replaced'),
    delete: t('삭제', 'Deleted'),
    restore: t('복구 전', 'Before restore'),
    'conflict-edit': t('편집 충돌', 'Edit conflict'),
    'conflict-delete': t('삭제 충돌', 'Delete conflict'),
  }
  return names[kind] ?? kind
}

export function compatibleModes(remote: Policy['mode']): [Policy['mode'], ...Policy['mode'][]] {
  if (remote === 'send-only') return ['receive-only']
  if (remote === 'receive-only') return ['send-only', 'two-way']
  return ['two-way', 'receive-only']
}
export function modeName(mode: Policy['mode'], t: T) {
  return mode === 'receive-only'
    ? t('수신 전용', 'Receive only')
    : mode === 'send-only'
      ? t('송신 전용', 'Send only')
      : t('양방향', 'Two-way')
}
export function shareState(status: Status) {
  const replies = Object.values(status.peers).map((p) => p.share)
  return (
    replies.find((s) => s && s !== 'ready' && s !== 'pending') ??
    replies.find((s) => s === 'pending')
  )
}
export function decisionLabel(reply: ShareDecision, t: T) {
  return {
    ready: t('연결됨', 'Paired'),
    pending: t('승인 대기', 'Pending'),
    declined: t('요청 거절됨', 'Declined'),
    unavailable: t('상대 정지', 'Paused'),
    key_changed: t('지문 변경', 'Key changed'),
    stale: t('요청 만료', 'Expired'),
    full: t('수신함 가득 참', 'Inbox full'),
    upgrade: t('업데이트 필요', 'Update'),
  }[reply]
}

export function folderProgress(state: Status) {
  const first = state.transfers?.[0]
  if (first && first.total) return Math.min(100, (100 * first.done) / first.total)
  if (state.scanning || state.error || state.summary.review) return undefined
  const done = state.completed ?? 0
  if (state.summary.pending && !state.current_transfers?.some((batch) => !batch.send))
    return (100 * done) / (done + state.summary.pending)
  return !state.active && state.last_transfer ? 100 : undefined
}

export function folderLabel(
  t: T,
  folder: Folder,
  state: Status,
  data: Data,
  online?: ReadonlySet<string>,
) {
  if (
    state.active &&
    !state.scanning &&
    !state.summary.review &&
    !state.error &&
    !data.settings.paused &&
    !folder.policy.paused
  )
    return t('동기화 중', 'Syncing')
  return stateText(t, folder, state, data, online)[0]
}
