import { beforeEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { call, engine, checkUpdate, type DesktopCommands, type EngineCommands } from './api'
import { defaults, type Data } from './model'
import fixture from './ipc.fixture.json'

vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true, invoke: vi.fn() }))
beforeEach(() => vi.clearAllMocks())

const name = '자료'
const peer = { id: 'peer', port: 7445, fingerprint: 'sample' }
const requests = {
  start: () => call('start'),
  locale: () => call('locale', { ko: true }),
  channel: () => call('channel'),
  add: () => call('add', { name, root: 'test', pairing: peer, policy: defaults }),
  policy: () => call('policy', { name, policy: defaults }),
  pair: () => call('pair', { name, ...peer }),
  revoke: () => call('revoke', { name, id: peer.id }),
  ping: () => call('ping', { id: peer.id }),
  probe: () => call('probe', { id: peer.id, port: peer.port }),
  pause: () => call('pause', { paused: true }),
  port: () => call('port', { port: 7445 }),
  open: () => call('open', { name }),
  browse: () => call('browse', { name, under: 'src', query: '', after: null, descending: false }),
  show_directory: () => call('show_directory', { name, under: 'src' }),
  history_bytes: () => call('history_bytes', { name }),
  file_history: () => engine('file_history', { name, path: 'docs/a.txt', offset: 0 }),
  tree: () => call('tree', { root: 'test', under: 'docs' }),
  deletion_review: () => call('deletion_review', { name, anchor: 'folder-id', enabled: false }),
  remove: () => call('remove', { name, anchor: 'folder-id' }),
  autostart: () => call('autostart', { enable: true }),
  status: () => engine('status'),
  requests: () => engine('requests'),
  stop: () => engine('stop'),
  reload: () => engine('reload'),
  accept_share: () =>
    engine('accept_share', {
      id: 'request',
      fingerprint: 'sample',
      mode: 'receive-only',
      path: 'test',
      existing: null,
    }),
  decline_share: () => engine('decline_share', { id: 'request' }),
  resend_share: () => engine('resend_share', { name, device: peer.id }),
  scan: () => engine('scan', { name, verify: true }),
  approve: () => engine('approve', { name, token: 'test-only' }),
  history: () => engine('history', { name, conflicts: false, offset: 0 }),
  compare: () => engine('compare', { name, id: 'version' }),
  restore: () => engine('restore', { name, id: 'version', keep: false }),
} satisfies Record<keyof DesktopCommands | keyof EngineCommands, () => Promise<unknown>>

it('모든 화면 명령이 Rust와 공유하는 요청 형식을 따른다', async () => {
  expect(Object.keys(requests).sort()).toStrictEqual(Object.keys(fixture.requests).sort())
  for (const [key, send] of Object.entries(requests)) {
    await send()
    expect(invoke).toHaveBeenLastCalledWith('call', {
      request: fixture.requests[key as keyof typeof requests],
    })
  }
})
it('엔진 상태 응답에서 전송 중인 파일과 처리량을 보존한다', async () => {
  const snapshot: Data = fixture.snapshot
  vi.mocked(invoke).mockResolvedValueOnce(snapshot)
  expect(await engine('status')).toEqual(snapshot)
})
it('업데이트 조회는 설치를 요청하지 않는다', async () => {
  vi.mocked(invoke).mockResolvedValueOnce('1.0.0-rc.3+build.124')
  expect(await checkUpdate()).toBe('1.0.0-rc.3+build.124')
  expect(invoke).toHaveBeenCalledExactlyOnceWith('check_update')
})
it('빌드 번호가 없는 응답을 새 업데이트로 안내하지 않는다', async () => {
  vi.mocked(invoke).mockResolvedValueOnce('1.0.0-rc.3')
  await expect(checkUpdate()).rejects.toThrow()
  vi.mocked(invoke).mockResolvedValueOnce(null)
  expect(await checkUpdate()).toBeNull()
})
