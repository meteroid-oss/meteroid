import type { FunctionComponent } from 'react'

interface PageLoaderProps {
  title?: string
}

/**
 * The app's bootstrap screen (session, organization, tenant): the page's background and nothing
 * else, so a quick load shows no flash of a logo. It still covers the half-loaded layout.
 */
const PageLoader: FunctionComponent<PageLoaderProps> = ({ title }) => (
  <div
    aria-busy="true"
    aria-label="Loading"
    className="fixed top-0 left-0 z-50 flex h-screen w-screen items-center justify-center bg-background text-sm text-muted-foreground"
  >
    {title && <h1>{title}</h1>}
  </div>
)

export default PageLoader
