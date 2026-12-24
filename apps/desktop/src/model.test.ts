import { expect, it } from 'vitest'
import { sample, bytes, stateText, defaults, type Data, type Folder, type Status } from './model'
const snap = (sent: number, received: number) =>
  ({ states: [{ name: 'docs', sent, received }] }) as Data
it('measures traffic using elapsed time and ignores resets', () => {
  expect(sample(snap(100, 200), snap(150, 240), 500)).toEqual({ up: 100, down: 80 })
  expect(sample(snap(100, 200), snap(10, 10), 500)).toEqual({ up: 0, down: 0 })
  expect(sample(undefined, snap(100, 100), 500)).toEqual({ up: 0, down: 0 })
})
it('labels binary units correctly', () => {
  expect(bytes(1048576)).toBe('1 MiB')
  expect(bytes(1024)).toBe('1 KiB')
})
it('never marks a blocked folder as synced', () => {
  const t = (_: string, en: string) => en
  const f: Folder = { name: 'work', root: '/work', policy: defaults, peers: [] }
  const data = { settings: { paused: false } } as Data
  const s = { summary: { review: { token: '123' } } } as Status
  expect(stateText(t, f, s, data)[0]).toBe('Review')
  data.settings.paused = true
  expect(stateText(t, f, s, data)[0]).toBe('Paused')
})
