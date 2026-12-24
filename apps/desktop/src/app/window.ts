import { getCurrentWindow } from '@tauri-apps/api/window'
const agent = typeof navigator === 'undefined' ? '' : navigator.userAgent
export const fileManager = /Macintosh/.test(agent)
  ? 'finder'
  : /Windows/.test(agent)
    ? 'explorer'
    : 'other'
export const mac = fileManager === 'finder' && typeof window !== 'undefined' && 'webkit' in window
export const closeWindow = () => getCurrentWindow().hide()
export const minimizeWindow = () => getCurrentWindow().minimize()
export const maximizeWindow = () => getCurrentWindow().toggleMaximize()
export const resizeWindow = () => getCurrentWindow().startResizeDragging('SouthEast')
