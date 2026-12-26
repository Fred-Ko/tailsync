import { StatusBar } from './StatusBar'
import type { ReactNode } from 'react'
import { CheckCircle2, ChevronDown, Info, TriangleAlert, CircleX } from 'lucide-react'
import { useDesktop } from '../app/workspace'
import appIcon from '../../src-tauri/icons/128x128.png'

export function AppIcon({ size }: { size: number }) {
  return (
    <img className="app-icon" src={appIcon} width={size} height={size} alt="" draggable={false} />
  )
}

export function FolderIcon({ size = 26 }: { size?: number }) {
  return (
    <svg aria-hidden="true" width={size} height={size} viewBox="0 0 40 40">
      <path d="M2 10Q2 6 6 6H15L19 10H34Q38 10 38 14V31H2Z" fill="#267DB0" />
      <rect x="4" y="12" width="32" height="16" rx="2" fill="#BCE8FF" />
      <rect x="2" y="13" width="36" height="22" rx="3" fill="var(--color-ts-folder)" />
      <path d="M5 14H35" fill="none" stroke="#ABDEFC" />
    </svg>
  )
}

type Children = { children: ReactNode }
export function Page({
  title,
  subtitle,
  children,
  actions,
  tools,
}: { tools?: ReactNode; title: string; subtitle?: ReactNode; actions?: ReactNode } & Children) {
  const { route, folder, status } = useDesktop()
  const embedded = route.inFolder && folder && status
  const Body = embedded ? 'section' : 'main'
  const Heading = embedded ? 'h2' : 'h1'
  return (
    <>
      <Body className="page">
        <div className="heading">
          <div className="row">
            <Heading className="grow cut" title={title}>
              {title}
            </Heading>
            {tools}
          </div>
          {subtitle && <small>{subtitle}</small>}
        </div>
        <hr />
        {children}
        {actions && <div className="actions">{actions}</div>}
      </Body>
      {!embedded && <StatusBar title={title} />}
    </>
  )
}
export function End({ children }: Children) {
  return (
    <>
      <span className="grow" />
      {children}
    </>
  )
}
export function Row({
  label,
  children,
  accent = false,
}: Children & { label: string; accent?: boolean }) {
  return (
    <div className="keyline">
      <span>{label}</span>
      <strong className={accent ? 'accent' : ''}>{children}</strong>
    </div>
  )
}
export function Field({ label, children }: Children & { label: string }) {
  return (
    <label className="field">
      <span>{label}</span>
      {children}
    </label>
  )
}
export function Select({ children }: Children) {
  return (
    <span className="select">
      {children}
      <ChevronDown size={18} />
    </span>
  )
}
export function Banner({
  tone = 'info',
  children,
}: Children & { tone?: 'ok' | 'warn' | 'bad' | 'info' }) {
  const Icon = { ok: CheckCircle2, warn: TriangleAlert, bad: CircleX, info: Info }[tone]
  return (
    <div className={'banner ' + tone} role={tone === 'bad' ? 'alert' : 'status'}>
      <Icon size={18} />
      <span>{children}</span>
    </div>
  )
}
export function Check({
  children,
  checked,
  change,
  disabled,
}: Children & { checked: boolean; change: (v: boolean) => void; disabled?: boolean }) {
  return (
    <label className="check">
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(e) => change(e.currentTarget.checked)}
      />
      {children}
    </label>
  )
}
export function Meter({
  label,
  value,
  caption,
}: {
  label: string
  value?: number
  caption?: ReactNode
}) {
  const percent = value === undefined ? undefined : Math.max(0, Math.min(100, value))
  return (
    <div className="meter">
      <div className="row">
        <strong className="cut">{label}</strong>
        <span className="grow" />
        <b className="mono">{percent === undefined ? '…' : Math.round(percent * 10) / 10 + '%'}</b>
      </div>
      <progress aria-label={label} value={percent} max="100" />
      {caption && <small>{caption}</small>}
    </div>
  )
}
export function FingerprintBox({ fingerprint }: { fingerprint: string }) {
  const { t } = useDesktop()
  return (
    <div className="fingerprint">
      <small>{t('인증서 지문', 'Certificate fingerprint')}</small>
      <code>
        {fingerprint
          .toUpperCase()
          .match(/.{1,32}/g)
          ?.map((line) => line.match(/.{1,8}/g)?.join(' '))
          .join('\n')}
      </code>
    </div>
  )
}
export function FileLine({
  name,
  size,
  detail,
  onClick,
  selected = false,
  icon,
}: {
  name: string
  size?: string
  detail?: ReactNode
  onClick?: () => void
  selected?: boolean
  icon?: ReactNode
}) {
  const children = (
    <>
      {icon}
      <span className="cut grow" title={name}>
        {name}
      </span>
      <small>{size}</small>
      {detail}
    </>
  )
  return onClick ? (
    <button
      className={'fileLine' + (selected ? ' chosen' : '')}
      aria-pressed={selected}
      onClick={onClick}
    >
      {children}
    </button>
  ) : (
    <div className="fileLine">{children}</div>
  )
}
