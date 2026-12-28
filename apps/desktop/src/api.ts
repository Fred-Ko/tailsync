import { Channel, invoke, isTauri } from '@tauri-apps/api/core'
import { uiText } from './language'
import type { Comparison, Data, Policy, ShareRequest, Version } from './contracts'

export type Pairing = { id: string; port: number; fingerprint: string }
type Named = { name: string }
type Revision = Named & { id: string }
export type BrowseCursor = { file: boolean; name: string }
export type BrowserEntry = {
  name: string
  directory: boolean
  modified: number
  size: number | null
  excluded: boolean
  indexed: boolean
  conflict: boolean
  pending: string[]
}
export type DirectoryPage = {
  items: BrowserEntry[]
  next: BrowseCursor | null
  folders: number
  files: number
}
export type DirectoryListing = { children: string[]; files: number }

// 명령의 인수와 반환값을 한 곳에서 연결한다. 인수 없는 명령에는 빈 객체도 필요 없다.
export type DesktopCommands = {
  start: [undefined, Data]
  locale: [{ ko: boolean }, null]
  channel: [undefined, number | null]
  add: [Named & { root: string; policy: Policy; pairing: Pairing | null }, null]
  policy: [Named & { policy: Policy }, null]
  pair: [Named & Pairing & { policy?: Policy }, null]
  revoke: [Named & { id: string }, null]
  ping: [{ id: string }, string]
  probe: [{ id: string; port: number }, string]
  pause: [{ paused: boolean }, null]
  port: [{ port: number }, null]
  open: [Named, null]
  browse: [
    Named & { under: string; query: string; after: BrowseCursor | null; descending: boolean },
    DirectoryPage,
  ]
  show_directory: [Named & { under: string }, null]
  history_bytes: [Named, number]
  tree: [{ root: string; under: string }, DirectoryListing]
  deletion_review: [Named & { anchor: string; enabled: boolean }, null]
  remove: [Named & { anchor: string }, null]
  autostart: [{ enable?: boolean } | undefined, boolean]
}

export type EngineCommands = {
  status: [undefined, Data]
  requests: [undefined, ShareRequest[]]
  stop: [undefined, null]
  reload: [undefined, null]
  accept_share: [
    {
      id: string
      fingerprint: string
      mode: Policy['mode']
      path: string | null
      existing: string | null
    },
    null,
  ]
  decline_share: [{ id: string }, null]
  resend_share: [Named & { device: string }, null]
  scan: [Named & { verify: boolean }, null]
  approve: [Named & { token: string }, null]
  history: [Named & { conflicts: boolean; offset: number }, Version[]]
  file_history: [Named & { path: string; offset: number }, Version[]]
  compare: [Revision, Comparison]
  restore: [Revision & { keep: boolean }, null]
}

type Args<T> = [T] extends [undefined] ? [] : undefined extends T ? [params?: T] : [params: T]

async function request<Result>(payload: object) {
  if (!isTauri())
    throw new Error(
      uiText('TailSync 데스크톱 앱에서 실행하세요.', 'Open the TailSync desktop app to continue.'),
    )
  return invoke<Result>('call', { request: payload })
}

export function call<K extends keyof DesktopCommands>(
  type: K,
  ...args: Args<DesktopCommands[K][0]>
) {
  return request<DesktopCommands[K][1]>({ ...args[0], type })
}
export function engine<K extends keyof EngineCommands>(op: K, ...args: Args<EngineCommands[K][0]>) {
  return request<EngineCommands[K][1]>({ type: 'engine', action: { ...args[0], op } })
}
export type UpdateProgress = { stage: 'downloading'; percent?: number } | { stage: 'installing' }
export type UpdateMode = 'off' | 'check' | 'install'
export type UpdateEvent =
  | { stage: 'checking' | 'current' }
  | { stage: 'available'; version: string }
  | { stage: 'failed'; reason: unknown }
  | UpdateProgress

export function configureUpdates(mode: UpdateMode, onEvent: (event: UpdateEvent) => void) {
  return invoke<void>('configure_updates', { mode, progress: new Channel(onEvent) })
}

export async function checkUpdate() {
  const version = await invoke<unknown>('check_update')
  if (version === null) return null
  if (typeof version !== 'string' || !/^[0-9A-Za-z.-]+\+build\.[1-9]\d*$/.test(version))
    throw new Error('Invalid release version')
  return version
}

export function installUpdate(version: string, onProgress: (progress: UpdateProgress) => void) {
  return invoke<void>('install_update', { version, progress: new Channel(onProgress) })
}
