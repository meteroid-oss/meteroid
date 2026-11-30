import { Link } from 'react-router'

import { useBasePath } from '@/hooks/useBasePath'

import type { CreditRuleLine } from '@/features/plans/creditRule'

/** "When credit runs out": the version's rule alone, or one line per denomination with the feature setting it. */
export const CreditRuleLines = ({ lines }: { lines: CreditRuleLine[] }) => {
  const basePath = useBasePath()
  if (lines.length === 1 && !lines[0].subject) return <>{lines[0].summary}</>
  return (
    <span className="flex flex-col gap-1">
      {lines.map((line, i) => (
        <span key={i}>
          {line.subject}: {line.summary}
          {line.setBy && (
            <>
              {' · Set by '}
              <Link
                to={`${basePath}/features/${line.setBy.featureId}`}
                className="font-medium text-brand hover:underline"
              >
                {line.setBy.featureName}
              </Link>
            </>
          )}
        </span>
      ))}
    </span>
  )
}
