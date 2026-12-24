import { Laptop, Monitor, Server, Smartphone, Tablet } from 'lucide-react'

export function DeviceIcon({ os }: { os?: string }) {
  const name = os?.toLowerCase() || ''
  if (/android|ios|iphone/.test(name)) return <Smartphone />
  if (/ipad/.test(name)) return <Tablet />
  if (/mac|darwin/.test(name)) return <Laptop />
  if (/linux|nas|server/.test(name)) return <Server />
  return <Monitor />
}
