import { useRef, useState } from 'react'

// React가 비활성 상태를 표시하기 전의 연속 입력도 하나의 제출로 처리한다.
export function useFormAction() {
  const inFlight = useRef(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const perform = async (action: () => Promise<unknown>) => {
    if (inFlight.current) return
    inFlight.current = true
    setBusy(true)
    setError('')
    try {
      await action()
    } catch (e) {
      setError(String(e))
    } finally {
      inFlight.current = false
      setBusy(false)
    }
  }
  return { busy, error, perform }
}
