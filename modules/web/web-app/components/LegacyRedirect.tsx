import { Navigate, useLocation, useParams } from 'react-router'

import { useBasePath } from '@/hooks/useBasePath'

/** An older path of a page, from bookmarks and sent emails: its rest (`*`) and query go to `to`. */
export const LegacyRedirect = ({ to }: { to: string }) => {
  const basePath = useBasePath()
  const { '*': rest } = useParams()
  const { search, hash } = useLocation()
  return <Navigate to={`${basePath}/${to}${rest ? `/${rest}` : ''}${search}${hash}`} replace />
}
