export type Policy = {
  auto_eco: boolean
  review_deletions: boolean
  profile: 'performance' | 'balanced' | 'eco'
  mode: 'two-way' | 'send-only' | 'receive-only'
  paused: boolean
  ignore: string[]
  history_mib: number
  reserve_mib: number
  bandwidth_kib: number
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
export type Review = {
  device?: string
  sizes?: number[]
  reason: string
  sample: string[]
  token: string
  count: number
}
export type TransferFile = {
  path: string
  send: boolean
  total: number
  done: number
  peer?: string
}
export type TransferReport = {
  peer?: string | null
  send: boolean
  completed: number
  payload: number
  reused: number
  resumed: number
  time: number
}
export type Status = {
  name: string
  summary: {
    files: number
    bytes: number
    pending: number
    conflicts: number
    review?: Review | null
    revision?: number
    hashed: number
    scanned: number
  }
  sent: number
  received: number
  completed?: number
  reused?: number
  active: number
  scanning: boolean
  watching: boolean
  transfers?: TransferFile[]
  queued?: TransferFile[]
  current_transfers?: TransferReport[]
  last_transfer?: TransferReport
  replayed?: boolean
  recent?: { path: string; size: number; deleted: boolean; local: boolean }[]
  error?: string | null
  peers: Record<
    string,
    {
      share?: ShareDecision | null
      last_sync: number
      error?: string | null
      connected: boolean
      stats: { reused: number; resumed: number; files: number }
    }
  >
}
export type Data = {
  identity: string
  settings: { inbox?: ShareRequest[]; folders: Folder[]; port: number; paused: boolean }
  network: { Self?: Device | null; Peer?: Record<string, Device> | null; BackendState: string }
  error?: string | null
  states: Status[]
}
export type Comparison = {
  current_hash?: string | null
  current_size?: number | null
  current_text?: string | null
  archived_text?: string | null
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
