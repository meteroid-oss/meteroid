import { ConnectError } from '@connectrpc/connect'
import { skipToken } from '@connectrpc/connect-query'
import { useEffect, useState } from 'react'
import { toast } from 'sonner'

import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { getFinanceExport } from '@/rpc/api/financeexports/v1/financeexports-FinanceExportsService_connectquery'
import { FinanceExportStatus } from '@/rpc/api/financeexports/v1/financeexports_pb'

import { financeExportUrl } from './financeExports'

import type { FinanceExport } from '@/rpc/api/financeexports/v1/financeexports_pb'

const POLL_MS = 2000

const errorMessage = (error: unknown) =>
  error instanceof ConnectError ? error.rawMessage : 'Something went wrong'

const download = (file: FinanceExport) => {
  if (!file.downloadToken) return
  const link = document.createElement('a')
  link.href = financeExportUrl(env.meteroidRestApiUri, file.id, file.downloadToken)
  link.download = file.filename
  link.click()
}

/**
 * Runs one finance export at a time: `start` queues it with the given call, then the file is
 * polled until ready and downloaded. `pending` covers the whole run.
 */
export const useFinanceExport = () => {
  const [id, setId] = useState<string>()
  const [starting, setStarting] = useState(false)

  const poll = useQuery(getFinanceExport, id ? { id } : skipToken, {
    refetchInterval: query =>
      query.state.data?.export?.status === FinanceExportStatus.RUNNING ? POLL_MS : false,
  })

  const file = poll.data?.export
  useEffect(() => {
    if (!id) return
    if (poll.error) {
      toast.error(errorMessage(poll.error))
      setId(undefined)
    } else if (file?.id === id && file.status === FinanceExportStatus.READY) {
      download(file)
      setId(undefined)
    } else if (file?.id === id && file.status === FinanceExportStatus.FAILED) {
      toast.error(file.errorMessage ?? 'The export failed')
      setId(undefined)
    }
  }, [id, file, poll.error])

  const start = async (call: () => Promise<{ export?: FinanceExport }>) => {
    setStarting(true)
    try {
      const res = await call()
      if (res.export) setId(res.export.id)
    } catch (error) {
      toast.error(errorMessage(error))
    } finally {
      setStarting(false)
    }
  }

  return { start, pending: starting || !!id }
}
