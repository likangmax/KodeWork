import { useCallback, useEffect, useRef, useState } from 'react'
import type { Dispatch, SetStateAction } from 'react'
import type { Host, RemoteFileMeta } from '../api'
import { isDesktop, saveHost, sftpDownload, sftpList, sftpUpload, subscribeSftp } from '../api'
import type { HostResponseScope } from '../runtime/hostResponseScope'
import type { translate } from '../i18n'

type Options = {
  selected: Host | null
  selectedId: string | null
  phase: 'idle' | 'connecting' | 'ready' | 'failed'
  activeTab: 'terminal' | 'local' | 'files' | 'preview' | 'actions'
  hostScope: HostResponseScope
  setHosts: Dispatch<SetStateAction<Host[]>>
  setMessage: (text: string) => void
  t: (key: Parameters<typeof translate>[1], ...args: string[]) => string
}

/** File listing and transfer state have one owner per desktop workspace. */
export function useFilesWorkspace({ selected, selectedId, phase, activeTab, hostScope, setHosts, setMessage, t }: Options) {
  const [filesPath, setFilesPath] = useState('/')
  const [files, setFiles] = useState<RemoteFileMeta[]>([])
  const [filesLoading, setFilesLoading] = useState(false)
  const [selectedRemote, setSelectedRemote] = useState<string | null>(null)
  const [transfers, setTransfers] = useState<Record<string, { status: string; transferred: number; total: number | null; speed: number; message?: string }>>({})
  const filesSeq = useRef(0)
  const dismissalTimers = useRef(new Map<string, number>())
  useEffect(() => {
    const timers = dismissalTimers.current
    return () => {
      for (const timer of timers.values()) window.clearTimeout(timer)
      timers.clear()
    }
  }, [selectedId])

  // ---- file panel ----
  const refreshFiles = useCallback(async () => {
    if (!selectedId || !isDesktop()) return
    const isCurrent = hostScope.accepts(selectedId)
    // Sequence guard: a slow response for an older path must not
    // overwrite the listing the user is currently looking at.
    const seq = ++filesSeq.current
    setFilesLoading(true)
    try {
      let listing = await sftpList(selectedId, filesPath)
      // Some SSH servers finish SFTP subsystem negotiation just after the
      // first successful request and can transiently return an empty root.
      // A Linux root directory cannot be genuinely empty in a usable host,
      // so retry that one ambiguous result before telling the user it is.
      if (filesPath === '/' && listing.length === 0 && seq === filesSeq.current && isCurrent()) {
        await new Promise((resolve) => window.setTimeout(resolve, 350))
        if (seq !== filesSeq.current || !isCurrent()) return
        listing = await sftpList(selectedId, filesPath)
      }
      if (seq === filesSeq.current && isCurrent()) setFiles(listing)
    } catch (error) {
      if (seq === filesSeq.current && isCurrent()) {
        setFiles([])
        setMessage(t('fileListFailed', String(error)))
      }
    } finally {
      if (seq === filesSeq.current && isCurrent()) setFilesLoading(false)
    }
  }, [selectedId, filesPath, setMessage, t, hostScope])

  // Directory navigation refreshes the list without recreating the per-host
  // native transfer subscription on every path change.
  const refreshFilesRef = useRef(refreshFiles)
  refreshFilesRef.current = refreshFiles
  useEffect(() => {
    if (activeTab !== 'files' || phase !== 'ready' || !selectedId) return
    void refreshFiles()
  }, [activeTab, phase, selectedId, refreshFiles])

  useEffect(() => {
    if (activeTab !== 'files' || phase !== 'ready' || !selectedId) return
    const isCurrent = hostScope.accepts(selectedId)
    // Subscribe per host: switching hosts must tear down the old
    // subscription, otherwise stale transfer events from the previous
    // host keep updating this panel and the new host gets no events.
    return subscribeSftp(selectedId, (event) => {
      if (!isCurrent()) return
      if ('State' in event) {
        const { id, status } = event.State
        setTransfers((map) => ({ ...map, [id]: { ...(map[id] ?? { transferred: 0, total: null, speed: 0 }), status } }))
        // An upload that just finished changed the remote listing.
        if (status === 'Completed') {
          void refreshFilesRef.current()
        }
        // Terminal transfer entries auto-dismiss after a grace period so
        // long-lived sessions do not accumulate stale rows.
        if (['Completed', 'Failed', 'Cancelled'].includes(status)) {
          const previous = dismissalTimers.current.get(id)
          if (previous !== undefined) window.clearTimeout(previous)
          const timer = window.setTimeout(() => {
            dismissalTimers.current.delete(id)
            if (!isCurrent()) return
            setTransfers((map) => {
              const next = { ...map }
              if (next[id] && ['Completed', 'Failed', 'Cancelled'].includes(next[id].status)) delete next[id]
              return next
            })
          }, 15000)
          dismissalTimers.current.set(id, timer)
        }
      } else if ('Progress' in event) {
        const { id, progress } = event.Progress
        setTransfers((map) => ({ ...map, [id]: { ...(map[id] ?? { status: 'Transferring' }), transferred: progress.transferred, total: progress.total, speed: progress.speed_bps } }))
      } else if ('Failed' in event) {
        const { id, message } = event.Failed
        setTransfers((map) => ({ ...map, [id]: { ...(map[id] ?? { transferred: 0, total: null, speed: 0 }), status: 'Failed', message } }))
      }
    })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeTab, phase, selectedId, hostScope])

  const onOpenRemote = (entry: RemoteFileMeta) => {
    if (entry.is_dir) {
      const base = filesPath === '/' ? '' : filesPath
      setFilesPath(base + '/' + entry.name)
      setSelectedRemote(null)
    } else {
      setSelectedRemote(filesPath === '/' ? '/' + entry.name : filesPath + '/' + entry.name)
    }
  }

  const onUploadClick = async () => {
    if (!selected) return
    const hostId = selected.id
    const remoteDirectory = filesPath
    const isCurrent = hostScope.accepts(hostId)
    const { open } = await import('@tauri-apps/plugin-dialog')
    const picked = await open({ multiple: true, directory: false })
    if (!isCurrent()) return
    const paths = Array.isArray(picked) ? picked : (picked ? [picked] : [])
    for (const localPath of paths) {
      if (!isCurrent()) return
      const name = localPath.split(/[\\/]/).pop() ?? 'file'
      const remote = remoteDirectory === '/' ? '/' + name : remoteDirectory + '/' + name
      try {
        await sftpUpload(hostId, localPath, remote)
      } catch (error) {
        if (isCurrent()) setMessage(t('uploadFailed', String(error)))
      }
    }
  }

  const pinCurrentFolder = async () => {
    if (!selected) return
    const updated = { ...selected, default_remote_path: filesPath }
    const isCurrent = hostScope.accepts(selected.id)
    if (isDesktop()) {
      try {
        await saveHost(updated)
      } catch (error) {
        if (isCurrent()) setMessage(t('pinFailed', String(error)))
        return
      }
    }
    setHosts((items) => items.map((host) => host.id === updated.id ? updated : host))
    if (isCurrent()) setMessage(t('pinnedDefaultDir', filesPath, selected.label))
  }

  const onDownloadClick = async () => {
    if (!selected || !selectedRemote) return
    const hostId = selected.id
    const remotePath = selectedRemote
    const isCurrent = hostScope.accepts(hostId)
    const { save } = await import('@tauri-apps/plugin-dialog')
    const name = remotePath.split('/').pop() ?? 'download'
    const target = await save({ defaultPath: name })
    if (!target || !isCurrent()) return
    try {
      await sftpDownload(hostId, remotePath, target)
    } catch (error) {
      if (isCurrent()) setMessage(t('downloadFailed', String(error)))
    }
  }

  const formatSize = (bytes: number): string => {
    if (bytes < 1024) return bytes + ' B'
    if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + ' KiB'
    if (bytes < 1024 * 1024 * 1024) return (bytes / (1024 * 1024)).toFixed(1) + ' MiB'
    return (bytes / (1024 * 1024 * 1024)).toFixed(1) + ' GiB'
  }

  return {
    filesPath, setFilesPath, files, setFiles, filesLoading, setFilesLoading,
    selectedRemote, setSelectedRemote, transfers, setTransfers, filesSeq,
    refreshFiles, onOpenRemote, onUploadClick, onDownloadClick, pinCurrentFolder, formatSize,
  }
}
