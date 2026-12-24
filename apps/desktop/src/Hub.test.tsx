import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import {
  defaults,
  fingerprintLines,
  hubState,
  indexLabel,
  onlineDeviceIds,
  sample,
  sharesByDevice,
  sortedDevices,
  versionKind,
  type Data,
  type Device,
  type Status,
  type Tab,
} from './model'
import { Hub, Identity } from './Hub'
import { Transfers, Network } from './Panels'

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
const makeState = (): Data => ({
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
function html(data: Data, tab: Tab = 'folders', copied = false) {
  return renderToStaticMarkup(
    <Hub
      {...{
        t,
        data,
        tab,
        copied,
        rate: { up: 0, down: 0 },
        go: noop,
        edit: noop,
        history: noop,
        approve: noop,
        choose: noop,
        pause: noop,
        refresh: noop,
        copy: noop,
        open: noop,
      }}
    />,
  )
}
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
  const data = makeState()
  data.settings.folders = []
  data.states = []
  data.network = { BackendState: 'NeedsLogin' }
  expect(html(data)).toContain('Choose folder')
  expect(html(data, 'devices')).toContain('Check network')
  expect(hubState(t, data, false).label).toBe('Offline')
  expect(renderToStaticMarkup(<Network {...{ data, t, refresh: noop }} />)).toContain(
    'Check Tailscale',
  )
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
  expect(renderToStaticMarkup(<Transfers data={d} t={t} rates={[]} />)).toContain(
    'All folders are paused',
  )
})
it('tracks counters across reordering, removals and restarts', () => {
  const first = makeState(),
    second = makeState()
  first.states.push({ ...first.states[0], name: 'Projects', sent: 450, received: 40 })
  second.states.unshift({ ...first.states[1], sent: 500, received: 50 } as Status)
  second.states.push({ ...first.states[0], name: 'NEW', sent: 999999 })
  expect(sample(first, second, 500)).toEqual({ up: 100, down: 20 })
  expect(versionKind('conflict-edit', t)).toBe('Edit conflict')
})

import { InvitationBanner, Requests } from './Requests'
import { compatibleModes, type ShareRequest } from './model'
const request: ShareRequest = {
  id: 'private-ticket',
  share: 'test',
  mode: 'two-way',
  device: { id: 'a', name: 'fedora', port: 7445 },
  received_at: 1,
  fingerprint: 'aaaaaaaa'.repeat(8),
}
it('shows a visible invitation to an unconfigured receiver without leaking the ticket', () => {
  const data = makeState()
  data.settings.inbox = [request]
  data.settings.folders = []
  data.states = []
  expect(hubState(t, data, false).view).toBe('requests')
  expect(html(data)).toContain('View requests')
  expect(html(data)).not.toContain('Add your first folder')
  const banner = renderToStaticMarkup(
    <InvitationBanner requests={[request]} t={t} onClick={noop} />,
  )
  expect(banner).toContain('fedora')
  expect(banner).toContain('test')
  expect(banner).not.toContain(request.id)
  const view = renderToStaticMarkup(<Requests data={data} t={t} done={noop} />)
  expect(view).toContain('Choose a folder')
  expect(view).toContain('Decline')
  expect(view).toContain('Accept share')
  expect(view).toMatch(/class="primary" disabled/)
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
  const view = renderToStaticMarkup(<Requests data={data} t={t} done={noop} />)
  expect(view).toContain('existing folder')
  expect(view).toContain('incompatible')
  expect(view).toMatch(/class="primary" disabled/)
  expect(compatibleModes('send-only')).toEqual(['receive-only'])
  expect(compatibleModes('receive-only')).not.toContain('receive-only')
})
