import { useState } from 'react'
import type { UpdateCheck } from '../api'
import { autostartStatus, checkForUpdates, installUpdate, setAutostart } from '../api'
import type { Translator } from '../i18n'

/** Settings panel state and native operations, independent from host selection. */
export function useWorkspaceSettings(t: Translator, setMessage: (text: string) => void) {
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [autoStart, setAutoStart] = useState(false)
  const [updateCheck, setUpdateCheck] = useState<UpdateCheck | null>(null)
  const [updateBusy, setUpdateBusy] = useState(false)

  const openSettings = () => {
    setSettingsOpen(true)
    void autostartStatus().then(setAutoStart).catch(() => {})
  }
  const closeSettings = () => setSettingsOpen(false)
  const onAutoStart = (enabled: boolean) => {
    setAutoStart(enabled)
    void setAutostart(enabled).then(setAutoStart).catch((error) => setMessage(t('autostartFailed', String(error))))
  }
  const onCheck = () => {
    if (updateBusy) return
    setUpdateBusy(true)
    void checkForUpdates().then(setUpdateCheck).catch((error) => setUpdateCheck({ status: 'error', error: String(error) })).finally(() => setUpdateBusy(false))
  }
  const onInstall = () => {
    if (updateBusy) return
    setUpdateBusy(true)
    void installUpdate().then((result) => {
      if (result.ok) {
        setUpdateCheck({ status: 'up-to-date' })
        setMessage(t('updateInstalled'))
      } else {
        setUpdateCheck({ status: 'error', error: result.error === 'desktop-only' ? t('updateDesktopOnly') : (result.error ?? t('installFailed')) })
      }
    }).finally(() => setUpdateBusy(false))
  }
  return { settingsOpen, autoStart, updateCheck, updateBusy, openSettings, closeSettings, onAutoStart, onCheck, onInstall }
}
