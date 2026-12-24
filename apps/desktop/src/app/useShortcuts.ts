import { useEffect, useEffectEvent } from 'react'
import { useDesktop } from './workspace'
import { closeWindow } from './window'

export function useShortcuts(overlay: boolean, dismiss: () => void) {
  const { route, back, go, folder, searchFolder, offline, error, fail, run, reload } = useDesktop()
  const handleKey = useEffectEvent((event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return
    const key = event.key.toLowerCase()
    const modifier = event.ctrlKey || event.metaKey
    if (document.querySelector('dialog[open]')) {
      if (modifier && key === 'r') event.preventDefault()
      return
    }
    if (overlay) {
      if (key === 'escape' || modifier) dismiss()
      if (key === 'escape') return
    }
    if (key === 'escape') {
      if (error) fail('')
      else if (route.view !== 'home') back()
      else void run(closeWindow)
      return
    }
    if (!modifier || event.altKey) return
    switch (key) {
      case '1':
        go('home')
        break
      case '2':
        go('devices')
        break
      case ',':
        go('settings')
        break
      case 'i':
        go('requests')
        break
      case 'n':
        if (!offline) go('add')
        break
      case 't':
        go('traffic', { name: folder?.name })
        break
      case 'f':
        searchFolder()
        break
      case 'r':
        reload()
        break
      case 'w':
        void run(closeWindow)
        break
      default:
        return
    }
    event.preventDefault()
  })
  useEffect(() => {
    const key = (event: KeyboardEvent) => handleKey(event)
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [])
}
