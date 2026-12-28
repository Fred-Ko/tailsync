import { expect, it } from 'vitest'
import fixture from '../ipc.fixture.json'
import type { Data } from '../model'
import { retainPosition } from './continuity'
import { compactPath } from '../ui/format'

it('이름이 같아도 다시 등록한 폴더에는 이전 전송 위치를 표시하지 않는다', () => {
  const data: Data = structuredClone(fixture.snapshot)
  const first = data.states[0]
  if (!first) throw new Error('시험 상태 누락')
  data.settings.folders = [
    {
      name: first.name,
      root: '/test/자료',
      anchor: 'first',
      peers: [],
      policy: { ...fixture.requests.policy.policy, profile: 'performance', mode: 'two-way' },
    },
  ]
  const next = structuredClone(data)
  next.error = '시험 연결 끊김'
  const state = next.states[0],
    folder = next.settings.folders[0]
  if (!state || !folder) throw new Error('시험 폴더 누락')
  state.active = 0
  state.transfers = []
  expect(retainPosition(data, next).states[0]?.transfers).toEqual(first.transfers)
  folder.anchor = 'replacement'
  expect(retainPosition(data, next).states[0]?.transfers).toEqual([])
})
it('긴 경로를 줄여도 파일명과 상위 경로가 보인다', () => {
  const full = '/Users/demo/' + '가'.repeat(60) + '/Header.tsx'
  expect(compactPath(full)).toMatch(/^\/Users\/demo\/.*….*Header.tsx$/)
  expect(compactPath('자료')).toBe('자료')
})
