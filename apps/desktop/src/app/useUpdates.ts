import { useCallback, useEffect, useRef, useState } from 'react'
import { call, checkUpdate, installUpdate, type UpdateProgress } from '../api'

const DAY = 24 * 60 * 60 * 1000
type UpdateState =
  | { stage: 'idle' | 'checking' | 'current' }
  | { stage: 'available'; version: string }
  | { stage: 'failed'; reason: unknown }
  | UpdateProgress

export function useUpdates(automatic: boolean) {
  const [build, setBuild] = useState<number | null>()
  const [state, setState] = useState<UpdateState>({ stage: 'idle' })
  const operation = useRef({ busy: false, generation: 0 })
  useEffect(() => {
    let active = true
    const session = operation.current
    call('channel').then(
      (value) => {
        if (active) setBuild(value)
      },
      () => {
        if (active) setBuild(null)
      },
    )
    return () => {
      active = false
      session.generation++
    }
  }, [])

  const check = useCallback(
    async (background?: AbortSignal) => {
      const session = operation.current
      if (!build || session.busy) return
      session.busy = true
      const request = ++session.generation
      setState({ stage: 'checking' })
      try {
        const next = await checkUpdate()
        if (request !== session.generation) return
        if (background?.aborted) setState({ stage: 'idle' })
        else setState(next ? { stage: 'available', version: next } : { stage: 'current' })
      } catch (reason) {
        if (request === session.generation)
          setState(background ? { stage: 'idle' } : { stage: 'failed', reason })
      } finally {
        session.busy = false
      }
    },
    [build],
  )

  useEffect(() => {
    if (!automatic || !build) return
    const background = new AbortController()
    const run = () => void check(background.signal)
    run()
    const timer = setInterval(run, DAY)
    return () => {
      background.abort()
      clearInterval(timer)
    }
  }, [automatic, build, check])

  const install = async () => {
    const session = operation.current
    if (session.busy || state.stage !== 'available') return
    session.busy = true
    const request = ++session.generation
    setState({ stage: 'downloading' })
    try {
      await installUpdate(state.version, (progress) => {
        if (request === session.generation) setState(progress)
      })
    } catch (reason) {
      if (request === session.generation) setState({ stage: 'failed', reason })
    } finally {
      // 설치 결과보다 늦게 도착한 진행 알림이 실패 상태를 지우지 않게 한다.
      session.generation++
      session.busy = false
    }
  }
  return { build, state, check, install }
}
