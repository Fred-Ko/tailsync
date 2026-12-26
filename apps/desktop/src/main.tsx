import { createRoot } from 'react-dom/client'
import { App } from './app/App'
import { mac } from './app/window'
import { browserLanguage, uiText } from './language'
import './style.css'

document.documentElement.dataset.platform = mac ? 'mac' : 'desktop'
document.documentElement.lang = browserLanguage()

const root = document.getElementById('root')
if (!root)
  throw new Error(
    uiText('앱을 표시할 영역을 찾지 못했습니다.', 'The app could not find its root element.'),
  )
createRoot(root).render(<App />)
