import { invoke, isTauri } from '@tauri-apps/api/core'
export type Policy = {
  auto_eco: boolean
  profile: 'performance' | 'balanced' | 'eco'
  mode: 'two-way' | 'send-only' | 'receive-only'
  paused: boolean
  ignore: string[]
  history_mib: number
  reserve_mib: number
  bandwidth_kib: number
}
export const defaults: Policy = {
  auto_eco: false,
  profile: 'performance',
  mode: 'two-way',
  paused: false,
  ignore: ['.DS_Store', 'Thumbs.db', 'desktop.ini'],
  history_mib: 10240,
  reserve_mib: 256,
  bandwidth_kib: 0,
}
export type Peer = { name: string; id: string; port: number }
export type Folder = { anchor?: string; name: string; root: string; policy: Policy; peers: Peer[] }
export type Device = {
  ID: string
  HostName: string
  OS: string
  TailscaleIPs: string[] | null
  Online: boolean
  DNSName: string
  CurAddr: string
  Relay: string
  LastSeen: string | null
}
export type Review = { reason: string; sample: string[]; token: string; count: number }
export type Status = {
  name: string
  summary: {
    files: number
    bytes: number
    pending: number
    conflicts: number
    review?: Review
    hashed: number
    scanned: number
  }
  sent: number
  received: number
  active: number
  scanning: boolean
  watching: boolean
  transfers?: { path: string; send: boolean; total: number; done: number }[]
  replayed?: boolean
  recent?: { path: string; size: number; deleted: boolean; local: boolean }[]
  error?: string
  peers: Record<
    string,
    {
      share?: ShareDecision | null
      last_sync: number
      error?: string
      connected: boolean
      stats: { reused: number; resumed: number; files: number }
    }
  >
}
export type Data = {
  identity: string
  settings: { inbox?: ShareRequest[]; folders: Folder[]; port: number; paused: boolean }
  network: { Self?: Device; Peer?: Record<string, Device>; BackendState: string }
  error?: string
  states: Status[]
}
export type Comparison = {
  current_hash?: string
  current_size?: number
  current_text?: string
  archived_text?: string
}
export type Version = {
  path: string
  id: string
  hash: string
  size: number
  kind: string
  time: number
  resolved: boolean
}
export type Rate = { up: number; down: number }
export async function call<T = unknown>(
  type: string,
  params: Record<string, unknown> = {},
): Promise<T> {
  if (!isTauri())
    throw new Error('TailSync requires the desktop application. Run pnpm tauri dev --release.')
  return invoke<T>('call', { request: { type, ...params } })
}
export const engine = <T = unknown>(op: string, params: Record<string, unknown> = {}) =>
  call<T>('engine', { action: { op, ...params } })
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
export function hubState(t: T, data: Data, offline: boolean) {
  const stats = totals(data)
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

export function indexLabel(data: Data, t: T) {
  const folders = data.settings.folders
  const paused = folders.filter((f) => f.policy.paused).length
  if (data.settings.paused || (folders.length > 0 && paused === folders.length))
    return folders.length + t('개 폴더 · 일시 정지', ' folders · Paused')
  if (paused || data.states.some((s) => s.error)) return folders.length + t('개 폴더', ' folders')
  const sum = totals(data)
  return sum.files.toLocaleString() + t('개 파일', ' files') + ' · ' + bytes(sum.bytes)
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

export type ShareRequest = {
  id: string
  share: string
  mode: Policy['mode']
  fingerprint: string
  device: Peer
  received_at: number
}
export type ShareDecision =
  'ready' | 'pending' | 'declined' | 'unavailable' | 'key_changed' | 'stale' | 'full' | 'upgrade'
export function compatibleModes(remote: Policy['mode']): Policy['mode'][] {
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
