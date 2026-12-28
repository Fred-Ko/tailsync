import type { T } from './model'

// Some embedded webviews silently accept window.confirm. Require a positive
// click or focused-keyboard activation inside an actual modal on every OS.
export function confirmAction(
  t: T,
  message: string,
  warning?: { title: string; accept: string; tone?: 'primary' | 'destructive' },
): Promise<boolean> {
  if (document.querySelector('dialog.confirm[open]')) return Promise.resolve(false)
  const dialog = document.createElement('dialog')
  dialog.className = 'confirm'
  const title = document.createElement('h3')
  const description = document.createElement('p')
  const actions = document.createElement('div')
  const cancel = document.createElement('button')
  const accept = document.createElement('button')
  title.textContent = warning?.title ?? t('변경 확인', 'Confirm changes')
  description.textContent = message
  description.id = 'action-message'
  dialog.setAttribute('aria-label', title.textContent)
  dialog.setAttribute('aria-describedby', description.id)
  actions.className = 'between'
  accept.className = warning?.tone ?? (warning ? 'destructive' : 'primary')
  cancel.textContent = t('취소', 'Cancel')
  accept.textContent = warning?.accept ?? t('확인', 'Confirm')
  cancel.autofocus = true
  cancel.onclick = () => dialog.close('cancel')
  accept.onclick = () => dialog.close('approve')
  dialog.onkeydown = (e) => e.stopPropagation()
  actions.append(cancel, accept)
  dialog.append(title, description, actions)
  document.body.append(dialog)
  return new Promise((resolve) => {
    dialog.onclose = () => {
      dialog.remove()
      resolve(dialog.returnValue === 'approve')
    }
    try {
      dialog.showModal()
    } catch {
      dialog.remove()
      resolve(false)
    }
  })
}
