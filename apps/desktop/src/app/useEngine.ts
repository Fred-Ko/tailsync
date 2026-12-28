import { useCallback, useEffect, useRef, useState } from 'react'
import { retainPosition } from '../transfers/continuity'
import { createRefresh } from './refresh'
import { listen } from '@tauri-apps/api/event'
import { call, engine } from '../api'
import { sample, statusInterval, type Data, type Rate } from '../model'

export function useEngine(
  fail: (s: string) => void,
  navigate: (page: 'requests') => void,
  ko: boolean,
) {
  const [data, setData] = useState<Data>(),
    [rates, plot] = useState<Rate[]>([])
  const [offline, disconnect] = useState(false)
  const snapshot = useRef('')
  const last = useRef<{ data: Data; at: number } | undefined>(undefined)
  const queue = useRef<ReturnType<typeof createRefresh> | null>(null)
  const refresh = useCallback<ReturnType<typeof createRefresh>>(
    (intent) => queue.current?.(intent) ?? Promise.resolve(),
    [],
  )
  const scheduled = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => {
    let active = true
    queue.current = createRefresh(async (start) => {
      if (!active) return
      try {
        const d = start ? await call('start') : await engine('status')
        if (!active) return
        const now = performance.now()
        if (!last.current || now - last.current.at >= 950) {
          const rate = sample(last.current?.data, d, now - (last.current?.at ?? 0))
          plot((old) => {
            if (!rate.up && !rate.down && !old.some((r) => r.up || r.down)) return old
            return [...old.slice(-59), rate]
          })
          last.current = { data: d, at: now }
        }
        // Avoid rebuilding every folder row and QR during identical idle polls.
        const next = JSON.stringify(d)
        if (next !== snapshot.current) {
          snapshot.current = next
          setData((previous) => retainPosition(previous, d))
        }
        disconnect(false)
      } catch (e) {
        if (!active) return
        disconnect(true)
        fail(String(e))
      }
    })
    void refresh('start')
    const wake = () => {
      if (!document.hidden) void refresh()
    }
    document.addEventListener('visibilitychange', wake)
    return () => {
      active = false
      queue.current = null
      clearTimeout(scheduled.current)
      document.removeEventListener('visibilitychange', wake)
    }
  }, [fail, refresh])

  const scheduleRefresh = (delay: number) => {
    if (!queue.current) return
    clearTimeout(scheduled.current)
    scheduled.current = setTimeout(refresh, delay)
  }
  const interval = statusInterval(data)
  useEffect(() => {
    const timer = setInterval(() => {
      if (!document.hidden) void refresh('poll')
    }, interval)
    return () => clearInterval(timer)
  }, [interval, refresh])

  useEffect(() => {
    let active = true
    const events = [
      listen('share-arrived', () => {
        if (active) void refresh()
      }),
      listen('share-inbox', () => {
        if (!active) return
        void refresh()
        if (!document.querySelector('dialog[open]')) navigate('requests')
      }),
      listen('tray-error', () => {
        if (active)
          fail(
            ko
              ? '트레이 명령을 처리할 수 없습니다. 다시 시도하세요.'
              : 'Tray command failed. Please try again.',
          )
      }),
    ]
    for (const event of events)
      void event.catch((e) => {
        if (active) fail(String(e))
      })
    return () => {
      active = false
      for (const event of events)
        void event
          .then(
            (stop) => stop(),
            () => undefined,
          )
          .catch((error) => console.warn('Could not remove the tray event listener', error))
    }
  }, [fail, navigate, refresh, ko])
  return { data, rates, refresh, scheduleRefresh, offline }
}
