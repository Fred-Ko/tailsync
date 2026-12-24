import { createRoot } from 'react-dom/client'
import { App } from './app/App'
import { mac } from './app/window'
import './style.css'

document.documentElement.dataset.platform = mac ? 'mac' : 'desktop'

const root = document.getElementById('root')
if (!root) throw new Error('앱을 표시할 영역을 찾지 못했습니다.')
createRoot(root).render(<App />)
