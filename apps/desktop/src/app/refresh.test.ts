import { expect, it, vi } from 'vitest'
import { createRefresh } from './refresh'

it('조회 중 쌓인 주기적 요청은 건너뛰고 새 기기 이벤트를 한 번 더 조회한다', async () => {
  let release!: () => void
  const blocked = new Promise<void>((resolve) => {
    release = resolve
  })
  const load = vi.fn(async () => blocked)
  const refresh = createRefresh(load)
  const first = refresh('start')
  await Promise.resolve()
  for (let i = 0; i < 100; i++) {
    expect(refresh('poll')).toBe(first)
    expect(refresh()).toBe(first)
  }
  expect(load.mock.calls).toEqual([[true]])
  release()
  await first
  expect(load.mock.calls).toEqual([[true], [false]])
})

it('주기적 요청만 겹치면 다시 조회하지 않는다', async () => {
  const load = vi.fn(async () => {})
  const refresh = createRefresh(load)
  const done = refresh('poll')
  await Promise.resolve()
  void refresh('poll')
  await done
  expect(load).toHaveBeenCalledTimes(1)
})

it('재시작이 일반 조회보다 앞서며 오류 후에도 새 요청을 처리한다', async () => {
  const load = vi.fn(async () => {}).mockRejectedValueOnce(new Error('시험 오류'))
  const refresh = createRefresh(load)
  await expect(refresh()).rejects.toThrow('시험 오류')
  const done = refresh('poll')
  await Promise.resolve()
  void refresh()
  void refresh('start')
  void refresh()
  await done
  expect(load.mock.calls).toEqual([[false], [false], [true]])
})
