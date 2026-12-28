import { useEffect, useRef, useState } from 'react'
import {
  call,
  checkUpdate,
  configureUpdates,
  installUpdate,
  type UpdateEvent,
  type UpdateMode,
} from '../api'

type UpdateState = { stage: 'idle' } | UpdateEvent

export function useUpdates(mode: UpdateMode) {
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

  // 창이 닫힌 뒤의 주기와 설치 시점은 웹뷰가 아닌 트레이에서 관리한다.
  useEffect(() => {
    if (!build) return
    let active = true
    void configureUpdates(mode, (event) => {
      if (active && !operation.current.busy) setState(event)
    }).catch(() => {
      if (active) setState({ stage: 'failed', reason: 'configure' })
    })
    return () => {
      active = false
    }
  }, [build, mode])

  const check = async () => {
    const session = operation.current
    if (!build || session.busy) return
    session.busy = true
    const request = ++session.generation
    setState({ stage: 'checking' })
    try {
      const next = await checkUpdate()
      if (request !== session.generation) return
      setState(next ? { stage: 'available', version: next } : { stage: 'current' })
    } catch (reason) {
      if (request === session.generation) setState({ stage: 'failed', reason })
    } finally {
      session.busy = false
    }
  }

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
