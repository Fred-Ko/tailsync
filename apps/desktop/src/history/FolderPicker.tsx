import { useDesktop } from '../app/workspace'
import { Select } from '../ui/kit'
export function FolderPicker({ view }: { view: 'history' | 'conflicts' | 'review' }) {
  const { data, folder, go, t, route } = useDesktop()
  if (route.inFolder || data.settings.folders.length < 2) return null
  return (
    <Select>
      <select
        aria-label={t('공유', 'Share')}
        value={folder?.name}
        onChange={(e) => go(view, { name: e.target.value }, true)}
      >
        {data.settings.folders.map((f) => (
          <option value={f.name} key={f.name}>
            {f.name}
          </option>
        ))}
      </select>
    </Select>
  )
}
