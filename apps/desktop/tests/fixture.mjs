import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { after, before } from 'node:test'
import { chromium, webkit } from 'playwright'
import { preview } from 'vite'

const engine = process.env.TS_UI_BROWSER ?? 'chromium'
assert.ok(['chromium', 'webkit'].includes(engine), '지원하지 않는 브라우저입니다.')
const browserType = engine === 'webkit' ? webkit : chromium
// macOS WebKit에서 버튼까지 순회할 때는 Option+Tab을 사용한다.
const focusNext = browserType === webkit && process.platform === 'darwin' ? 'Alt+Tab' : 'Tab'

let browser
let server
let url
const fixture = JSON.parse(
  await readFile(new URL('../src/ipc.fixture.json', import.meta.url), 'utf8'),
)

before(async () => {
  server = await preview({ preview: { host: '127.0.0.1', port: 0, open: false } })
  url = server.resolvedUrls.local[0]
  browser = await browserType.launch()
})
after(async () => {
  await browser?.close()
  await server?.close()
})

async function desktop(
  t,
  { offline = false, storageBlocked = false, empty = false, locale = 'ko-KR', build = null } = {},
) {
  const page = await browser.newPage({ viewport: { width: 752, height: 498 }, locale })
  const errors = []
  page.on('pageerror', (error) => errors.push(error.message))
  t.after(async () => {
    await page.close()
    assert.deepEqual(errors, [])
  })
  page.setDefaultTimeout(5000)
  await page.addInitScript(
    ({ fixture, offline, storageBlocked, empty, build }) => {
      const { snapshot, requests } = fixture
      const device = {
        ID: 'studio',
        HostName: '시험 기기',
        OS: 'Linux',
        TailscaleIPs: ['127.0.0.1'],
        Online: true,
        DNSName: '',
        CurAddr: '',
        Relay: '',
        LastSeen: null,
      }
      snapshot.network = {
        BackendState: 'Running',
        Self: { ...device, ID: 'local' },
        Peer: { studio: device },
      }
      const template = snapshot.states[0]
      snapshot.settings.folders = (empty ? [] : ['자료', '사진']).map((name) => ({
        name,
        root: '/test/' + name,
        anchor: 'id-' + name,
        policy: requests.policy.policy,
        peers: [],
      }))
      snapshot.states = snapshot.settings.folders.map(({ name }) => ({
        ...snapshot.states[0],
        name,
        active: 0,
        transfers: [],
        watching: true,
      }))
      const listeners = new Map()
      window.testApp = {
        snapshot,
        offline,
        requests: [],
        pending: [],
        updates: [],
        policies: [],
        emit: (event) => listeners.get(event)?.(),
      }
      if (storageBlocked) {
        Object.defineProperty(window, 'localStorage', {
          get() {
            throw new DOMException('저장소 접근 불가', 'SecurityError')
          },
        })
      }
      window.isTauri = true
      window.__TAURI_INTERNALS__ = {
        transformCallback: (handler) => handler,
        invoke: async (cmd, args) => {
          if (cmd === 'plugin:event|listen') {
            listeners.set(args.event, args.handler)
            return args.event
          }
          if (cmd === 'plugin:event|unlisten') return
          if (cmd === 'plugin:dialog|open') return '/test/Projects'
          if (cmd === 'configure_updates') {
            window.testApp.policies.push(args.mode)
            window.testApp.background = args.progress
            return null
          }
          if (cmd === 'check_update' || cmd === 'install_update') {
            window.testApp.updates.push({ cmd, version: args?.version })
            return window.testApp.updater?.(cmd, args) ?? null
          }
          if (cmd !== 'call') throw new Error('예상하지 못한 호출 ' + cmd)
          const { request } = args
          window.testApp.requests.push(request)
          const name = request.action?.op ?? request.type
          if (name === 'start' || name === 'status') {
            if (window.testApp.offline) throw new Error('시험 엔진 연결 실패')
            return structuredClone(snapshot)
          }
          if (name === 'approve')
            snapshot.states.find((s) => s.name === request.action.name).summary.review = null
          if (name === 'decline_share')
            snapshot.settings.inbox = snapshot.settings.inbox.filter(
              (r) => r.id !== request.action.id,
            )
          if (name === 'restore' && request.action.keep)
            snapshot.states.find((s) => s.name === request.action.name).summary.conflicts = 0
          if (name === 'history_bytes') return 3072 * 1048576
          if (name === 'ping') return 'pong 12ms'
          if (name === 'add') {
            snapshot.settings.folders.push({
              name: request.name,
              root: request.root,
              anchor: 'created',
              policy: request.policy,
              peers: [],
            })
            snapshot.states.push({ ...template, active: 0, transfers: [], name: request.name })
          }
          if (name === 'deletion_review') {
            if (window.testApp.reviewError) throw new Error(window.testApp.reviewError)
            const folder = snapshot.settings.folders.find((f) => f.name === request.name)
            if (!folder || folder.anchor !== request.anchor) throw new Error('폴더 정보 변경')
            folder.policy = { ...folder.policy, review_deletions: request.enabled }
          }
          if (name === 'remove') {
            if (window.testApp.removeError) throw new Error(window.testApp.removeError)
            const current = snapshot.settings.folders.find((f) => f.name === request.name)
            if (!current || current.anchor !== request.anchor) throw new Error('폴더 정보 변경')
            snapshot.settings.folders = snapshot.settings.folders.filter((f) => f !== current)
            snapshot.states = snapshot.states.filter((s) => s.name !== request.name)
          }
          if (name === 'policy') {
            snapshot.settings.folders.find((f) => f.name === request.name).policy = request.policy
          }
          if (name === 'pause') snapshot.settings.paused = request.paused
          if (name === 'show_directory' && window.testApp.openError)
            throw new Error(window.testApp.openError)
          if (name === 'browse') {
            const names = request.under ? ['Header.tsx', 'Button.tsx'] : ['src']
            return {
              items: names
                .filter((n) => n.toLowerCase().includes(request.query.toLowerCase()))
                .map((n) => ({
                  name: n,
                  directory: n === 'src',
                  modified: 10123,
                  size: 8192,
                  excluded: false,
                  indexed: true,
                  conflict: false,
                  pending: [],
                })),
              folders: request.under ? 0 : 1,
              files: request.under ? 2 : 0,
              next: null,
            }
          }
          if (name === 'history' || name === 'compare' || name === 'file_history') {
            return new Promise((resolve, reject) =>
              window.testApp.pending.push({ resolve, reject, action: request.action }),
            )
          }
          if (name === 'pair' && window.testApp.pairError) throw new Error(window.testApp.pairError)
          if (name === 'probe') return window.testApp.fingerprint ?? 'a'.repeat(64)
          if (name === 'tree') return { children: ['[보존]*'], files: 0 }
          if (name === 'autostart') return false
          if (name === 'channel') return build
          return null
        },
      }
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
        unregisterListener: (event) => listeners.delete(event),
      }
    },
    { fixture, offline, storageBlocked, empty, build },
  )
  await page.goto(url)
  return page
}

const button = (page, name) => page.getByRole('button', { name, exact: true })
const folder = (page, name) => page.getByTitle('/test/' + name)
const waitForPending = (page, n) =>
  page.waitForFunction((n) => window.testApp.pending.length === n, n)

export { focusNext, desktop, fixture, button, folder, waitForPending }
