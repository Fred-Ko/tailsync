import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import {
  compatibleModes,
  defaults,
  isValidPort,
  remotePort,
  type ShareRequest,
  fingerprintLines,
  hubState,
  indexLabel,
  onlineDeviceIds,
  sample,
  statusInterval,
  sharesByDevice,
  sortedDevices,
  versionKind,
  type Data,
  type Folder,
  type Device,
  type Status,
  type Tab,
} from './model'
import { Desktop } from './app/App'
import { useNavigation, type View } from './app/useNavigation'
import { usePreferences } from './app/usePreferences'
import { useActions } from './app/useActions'
import { Identity } from './home/Identity'

const t = (_: string, en: string) => en
const device = (name: string, online = true): Device => ({
  ID: name,
  HostName: name,
  Online: online,
  OS: 'Linux',
  TailscaleIPs: ['127.0.0.1'],
  DNSName: '',
  CurAddr: '',
  Relay: '',
  LastSeen: null,
})
type TestData = Data & {
  states: [Status, ...Status[]]
  settings: { folders: [Folder, ...Folder[]] }
}
const makeState = (): TestData => ({
  identity: 'abc123ef'.repeat(8),
  settings: {
    paused: false,
    port: 7445,
    folders: [
      {
        name: 'Camera Roll',
        root: '/tmp/camera',
        peers: [{ name: 'Studio', id: 'Studio', port: 7445 }],
        policy: { ...defaults },
      },
    ],
  },
  network: {
    Self: device('This workstation'),
    BackendState: 'Running',
    Peer: { c: device('Bedroom', false), b: device('Studio'), a: device('Archive') },
  },
  states: [
    {
      name: 'Camera Roll',
      summary: { files: 7, bytes: 2048, pending: 0, conflicts: 0, hashed: 2, scanned: 2 },
      peers: {},
      sent: 34,
      received: 12,
      active: 0,
      watching: true,
      scanning: false,
    },
  ],
})
const noop = () => {}
function Scenario({ data, view, copied }: { data: Data; view: View; copied: boolean }) {
  const actions = useActions()
  const prefs = usePreferences(actions.fail, view)
  const navigation = useNavigation(actions.fail, { view })
  return (
    <Desktop
      data={data}
      navigation={navigation}
      prefs={{ ...prefs, t, ko: false }}
      actions={{ ...actions, notice: copied ? 'Fingerprint copied.' : '' }}
      rates={[]}
      offline={false}
      refresh={async () => {}}
      reload={noop}
      retry={noop}
    />
  )
}
function html(data: Data, tab: Tab | View = 'folders', copied = false) {
  return renderToStaticMarkup(
    <Scenario data={data} view={tab === 'folders' ? 'home' : tab} copied={copied} />,
  )
}
it('uses singular English nouns for one file, folder, or operation', () => {
  const data = makeState()
  const state = data.states[0]
  state.summary.files = 0
  expect(indexLabel(data, t)).toBe('0 files · 2 KiB')
  state.summary.files = 1
  expect(indexLabel(data, t)).toBe('1 file · 2 KiB')
  data.settings.paused = true
  expect(indexLabel(data, t)).toBe('1 folder · Paused')
  data.settings.paused = false
  state.scanning = true
  state.summary.scanned = 1
  expect(html(data)).toContain('1 item scanned')
  state.scanning = false
  state.active = 1
  state.completed = 1
  expect(html(data, 'traffic')).toContain('1 item processed')
})
it('shows live scan counts and restores idle polling when work finishes', () => {
  const data = makeState()
  expect(statusInterval(data)).toBe(1000)
  data.states[0].scanning = true
  expect(statusInterval(data)).toBeLessThanOrEqual(250)
  expect(html(data)).toContain('2 items scanned')
  data.states[0].scanning = false
  data.states[0].active = 1
  expect(statusInterval(data)).toBeLessThanOrEqual(250)
  data.states[0].active = 0
  expect(statusInterval(data)).toBe(1000)
})
it('shows batch progress when duplicate files need no network payload', () => {
  const data = makeState()
  Object.assign(data.states[0], { active: 1, completed: 517, reused: 2097152 })
  expect(html(data)).toContain('517 items processed')
  const traffic = html(data, 'traffic')
  expect(traffic).toContain('517 items processed')
  expect(traffic).toContain('Reused')
  expect(traffic).toContain('2.1 MB')
  data.states[0].transfers = [{ path: 'next', send: true, total: 10000, done: 1234 }]
  expect(html(data)).toContain('12.3%')
})
it('separates folder actions and the device list without exposing private state', () => {
  const d = makeState()
  const home = html(d)
  expect(home).toContain('Add folder')
  expect(home).toContain('Up to date')
  expect(home).toContain('Camera Roll')
  expect(home).not.toContain('Bedroom')
  expect(home).toContain('7 files')
  expect(home).toContain('Show my certificate fingerprint')
  const devices = html(d, 'devices')
  expect(devices).toContain('Copy fingerprint')
  expect(devices).toContain('1 shared')
  expect(devices).toContain('Offline')
  expect(devices).not.toContain('Camera Roll')
  expect(html(d, 'devices', true)).toContain('Copied')
  expect(onlineDeviceIds(d)).toEqual(new Set(['Studio', 'Archive']))
  expect(sortedDevices(d).map((p) => p.ID)).toEqual(['Archive', 'Studio', 'Bedroom'])
  expect(sharesByDevice(d.settings.folders).get('Studio')).toBe(1)
})
it('offers onboarding with no folders and no Tailscale identity', () => {
  const data: Data = makeState()
  data.settings.folders = []
  data.states = []
  data.network = { BackendState: 'NeedsLogin' }
  expect(html(data)).toContain('Choose a folder')
  expect(html(data, 'devices')).toContain('Check network')
  expect(hubState(t, data, false).label).toBe('Offline')
  expect(html(data, 'network')).toContain('Check Tailscale')
})
it('keeps the full fingerprint available for out-of-band verification', () => {
  const data = makeState()
  const lines = fingerprintLines(data.identity)
  expect(lines.split('\n')).toHaveLength(2)
  expect(lines.replace(/\s/g, '')).toBe(data.identity)
  expect(renderToStaticMarkup(<Identity {...{ data, t, copy: noop }} />)).toContain(lines)
})
it('gives review and conflicts higher priority than traffic and escapes file names', () => {
  const data = makeState(),
    s = data.states[0]
  s.active = 1
  expect(hubState(t, data, false).view).toBe('traffic')
  s.summary.conflicts = 2
  expect(hubState(t, data, false).view).toBe('conflicts')
  s.summary.review = {
    reason: 'incoming-delete',
    sample: ['<img>'],
    token: 'do-not-render',
    count: 1,
  }
  expect(hubState(t, data, false).view).toBe('folders')
  const view = html(data)
  expect(view).toContain('Incoming deletion request')
  expect(html(data, 'review')).toContain('1 change on hold')
  expect(view).toContain('&lt;img&gt;')
  expect(view).not.toContain('do-not-render')
  expect(hubState(t, data, true).label).toBe('Stopped')
})
it('distinguishes pause from an empty folder and provides resume', () => {
  const d = makeState()
  d.settings.paused = true
  expect(indexLabel(d, t)).toContain('Paused')
  expect(html(d)).toContain('Resume all')
  expect(html(d)).not.toContain('0 files')
  expect(html(d, 'traffic')).toContain('All folders are paused')
})
it('tracks counters across reordering, removals and restarts', () => {
  const first = makeState(),
    second = makeState()
  const projects = { ...first.states[0], name: 'Projects', sent: 450, received: 40 }
  first.states.push(projects)
  second.states.unshift({ ...projects, sent: 500, received: 50 })
  second.states.push({ ...first.states[0], name: 'NEW', sent: 999999 })
  expect(sample(first, second, 500)).toEqual({ up: 100, down: 20 })
  expect(versionKind('conflict-edit', t)).toBe('Edit conflict')
})

const request: ShareRequest = {
  id: 'private-ticket',
  share: 'test',
  mode: 'two-way',
  device: { id: 'a', name: 'fedora', port: 7445 },
  received_at: 1,
  fingerprint: 'aaaaaaaa'.repeat(8),
}
it('shows a visible invitation to an unconfigured receiver without leaking the ticket', () => {
  const data: Data = makeState()
  data.settings.inbox = [request]
  data.settings.folders = []
  data.states = []
  expect(hubState(t, data, false).view).toBe('requests')
  expect(html(data)).toContain('View requests')
  expect(html(data)).not.toContain('Add your first folder')
  const banner = html(data)
  expect(banner).toContain('fedora')
  expect(banner).toContain('test')
  expect(banner).not.toContain(request.id)
  const view = html(data, 'requests')
  expect(view).toContain('Review request')
  expect(view).toContain('Decline')
  expect(view).not.toContain('Accept share')
  expect(view).not.toContain('private-ticket')
})
it('distinguishes pending and declined requests from network and sync success', () => {
  const data = makeState()
  data.states[0].peers.Studio = {
    share: 'pending',
    connected: false,
    last_sync: 0,
    stats: { reused: 0, resumed: 0, files: 0 },
  }
  expect(hubState(t, data, false).label).toBe('Pending')
  expect(html(data)).toContain('Requests')
  expect(html(data)).not.toContain('Up to date')
  data.states[0].peers.Studio.share = 'declined'
  expect(html(data)).toContain('Declined')
})
it('requires compatible directions and explicit review for existing shares', () => {
  const data = makeState()
  data.settings.inbox = [{ ...request, share: 'Camera Roll', mode: 'send-only' }]
  const view = html(data, 'requests')
  expect(view).toContain('existing folder')
  expect(view).toContain('incompatible')
  expect(view).not.toContain('Accept share')
  expect(compatibleModes('send-only')).toEqual(['receive-only'])
  expect(compatibleModes('receive-only')).not.toContain('receive-only')
})

it('모든 포트 입력란은 같은 정수 범위와 상대 기기 설정을 사용한다', () => {
  expect([1, 7445, 65535].every(isValidPort)).toBe(true)
  expect([NaN, Infinity, -1, 0, 7445.5, 65536].some(isValidPort)).toBe(false)
  const data = makeState()
  data.settings.folders[0].peers = [{ id: 'other', port: 8123, name: '상대' }]
  expect(remotePort(data, 'new')).toBe(7445)
  expect(remotePort(data, 'other')).toBe(8123)
})

it('상태 목록이 섞이거나 일부 누락돼도 다른 폴더에 삭제 승인 동작을 표시하지 않는다', () => {
  const data = makeState()
  const original = data.states[0]
  data.states[0] = {
    ...original,
    name: 'Unrelated',
    summary: {
      ...original.summary,
      review: { reason: 'deletion', token: 'test-only', count: 3, sample: ['unexpected'] },
    },
  }
  expect(html(data)).toContain('Waiting for status')
  expect(html(data)).not.toContain('Review and approve')
  expect(html(data)).not.toContain('unexpected')
  data.states.push(original)
  expect(html(data)).toContain('Up to date')
  expect(html(data)).not.toContain('unexpected')
  data.settings.folders[0].policy = { ...defaults, paused: true }
  const page = html(data, 'traffic')
  expect(page).toContain('Camera Roll')
  expect(page).toContain('Paused')
})

it('5GB 중복 복사는 추가 본문 없이 진행률을 표시하고 완료 후에도 재사용량을 유지한다', () => {
  const data = makeState()
  const status = data.states[0]
  const copies = 2500
  const bytes = 2_000_000
  status.active = 1
  status.sent = 0
  status.received = 0
  for (const completed of [25, 1250, 2475]) {
    status.completed = completed
    status.reused = completed * bytes
    status.summary.pending = copies - completed
    const view = html(data, 'traffic')
    expect(view).toContain('Reusing content')
    expect(view).toContain(`value="${(completed / copies) * 100}"`)
    expect(view).not.toContain('Sync complete')
  }
  status.active = 0
  status.completed = 0
  status.summary.pending = 0
  status.sent = 1234
  status.last_transfer = {
    send: false,
    completed: copies,
    payload: 0,
    reused: copies * bytes,
    resumed: 0,
    time: 1,
  }
  const completed = html(data, 'traffic')
  expect(completed).toContain('Sync complete')
  expect(completed).toContain('100%')
  expect(completed).toContain('5 GB')
  expect(completed.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ')).toContain('File payload 0 B')
})
