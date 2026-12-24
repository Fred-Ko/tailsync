import { useEffect, useState } from 'react'
import { type Data, type T } from '../model'

export function useActions() {
  const [error, fail] = useState('')
  const [notice, say] = useState('')
  const run = async (fn: () => Promise<unknown>, message = '') => {
    fail('')
    try {
      await fn()
      if (message) say(message)
    } catch (e) {
      fail(String(e))
    }
  }
  useEffect(() => {
    if (notice) {
      const timer = setTimeout(() => say(''), 2400)
      return () => clearTimeout(timer)
    }
  }, [notice])
  return { error, fail, notice, say, run }
}
export type RunAction = ReturnType<typeof useActions>['run']
export async function copyText(value: string, t: T) {
  try {
    await navigator.clipboard.writeText(value)
  } catch {
    const focus = document.activeElement
    const buffer = document.createElement('textarea')
    buffer.value = value
    buffer.className = 'clipboard'
    document.body.append(buffer)
    try {
      buffer.select()
      if (!document.execCommand('copy'))
        throw new Error(t('클립보드에 복사할 수 없습니다.', 'Could not copy to clipboard.'))
    } finally {
      buffer.remove()
      if (focus instanceof HTMLElement) focus.focus({ preventScroll: true })
    }
  }
}

export function copyFingerprint(data: Data, t: T, run: RunAction) {
  return run(
    () => copyText(data.identity, t),
    t('기기 지문을 복사했습니다.', 'Fingerprint copied.'),
  )
}
