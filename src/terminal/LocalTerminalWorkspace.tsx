import { lazy, memo, Suspense, useCallback, useEffect, useEffectEvent, useMemo, useState } from 'react'
import type { LocalTerminalCapabilities, LocalTerminalDescriptor, LocalTerminalKind } from '../api'
import { localTerminalCapabilities, localTerminalClose, localTerminalOpen } from '../api'
import { Icon } from '../icons'
import type { Language, TranslationKey } from '../i18n'
import { translate } from '../i18n'

const LocalTerminalPane = lazy(async () => import('./LocalTerminalPane').then((module) => ({ default: module.LocalTerminalPane })))

type Props = { language: Language; visible: boolean; onStatus: (message: string) => void }

const kindLabel: Record<LocalTerminalKind, string> = {
  power_shell: 'PowerShell',
  command_prompt: 'CMD',
  wsl: 'WSL',
  posix_shell: 'POSIX sh',
}

export const LocalTerminalWorkspace = memo(function LocalTerminalWorkspace({ language, visible, onStatus }: Props) {
  const t = useCallback((key: TranslationKey, ...args: string[]) => translate(language, key, ...args), [language])
  const [capabilities, setCapabilities] = useState<LocalTerminalCapabilities | null>(null)
  const [terminals, setTerminals] = useState<LocalTerminalDescriptor[]>([])
  const [activeId, setActiveId] = useState<number | null>(null)
  const [wslDistribution, setWslDistribution] = useState('')
  const [opening, setOpening] = useState<LocalTerminalKind | null>(null)

  const reportCapabilityError = useEffectEvent((error: unknown) => {
    onStatus(t('localCapabilitiesFailed', String(error)))
  })
  const closeOpenTerminals = useEffectEvent(() => {
    for (const terminal of terminals) void localTerminalClose(terminal.id).catch(() => {})
  })

  const refreshCapabilities = useCallback(async () => {
    try {
      const result = await localTerminalCapabilities()
      setCapabilities(result)
      setWslDistribution((current) => current || result.wsl_distributions[0] || '')
    } catch (error) {
      onStatus(t('localCapabilitiesFailed', String(error)))
    }
  }, [t, onStatus])

  useEffect(() => {
    let active = true
    void localTerminalCapabilities().then((result) => {
      if (!active) return
      setCapabilities(result)
      setWslDistribution((current) => current || result.wsl_distributions[0] || '')
    }).catch((error) => {
      if (active) reportCapabilityError(error)
    })
    return () => { active = false }
  }, [])

  const openTerminal = useCallback(async (kind: LocalTerminalKind) => {
    if (kind === 'wsl' && !wslDistribution) {
      onStatus(t('noWsl'))
      return
    }
    setOpening(kind)
    try {
      const descriptor = await localTerminalOpen(kind, kind === 'wsl' ? wslDistribution : undefined)
      setTerminals((current) => [...current, descriptor])
      setActiveId(descriptor.id)
      onStatus(t('localOpened', descriptor.label))
    } catch (error) {
      onStatus(t('localOpenFailed', String(error)))
    } finally {
      setOpening(null)
    }
  }, [t, onStatus, wslDistribution])

  const closeTerminal = useCallback((id: number) => {
    void localTerminalClose(id).catch((error) => onStatus(t('localCloseFailed', String(error))))
    setTerminals((current) => {
      const next = current.filter((terminal) => terminal.id !== id)
      setActiveId((active) => active === id ? (next.at(-1)?.id ?? null) : active)
      return next
    })
  }, [t, onStatus])

  useEffect(() => () => { closeOpenTerminals() }, [])

  const available = useMemo(() => capabilities ?? {
    powershell: false, command_prompt: false, wsl: false, wsl_distributions: [], posix_shell: false,
  }, [capabilities])

  return <section className="terminal-card local-terminal-card" style={{ display: visible ? undefined : 'none' }}>
    <div className="terminal-head local-terminal-head">
      <span><i className="dot online" /> {t('localTerminal')}</span>
      <span className="terminal-tools local-terminal-tools">
        {available.posix_shell && <button className="mini" disabled={opening !== null} onClick={() => void openTerminal('posix_shell')} title={t('posixShell')}><Icon name="plus" size={11} />sh</button>}
        {!available.posix_shell && <>
        <button className="mini" disabled={!available.powershell || opening !== null} onClick={() => void openTerminal('power_shell')} title={t('powershell')}><Icon name="plus" size={11} />PowerShell</button>
        <button className="mini" disabled={!available.command_prompt || opening !== null} onClick={() => void openTerminal('command_prompt')} title={t('commandPrompt')}><Icon name="plus" size={11} />CMD</button>
        </>}
        {available.wsl && <>
          <select aria-label={t('wslDistribution')} value={wslDistribution} onChange={(event) => setWslDistribution(event.target.value)} disabled={opening !== null}>
            <option value="">{t('chooseWsl')}</option>
            {available.wsl_distributions.map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
          <button className="mini" disabled={!wslDistribution || opening !== null} onClick={() => void openTerminal('wsl')} title={t('openWsl')}><Icon name="plus" size={11} />WSL</button>
        </>}
        <button className="icon-btn" onClick={() => void refreshCapabilities()} title={t('refreshLocal')} aria-label={t('refreshLocal')}><Icon name="refresh" size={12} /></button>
      </span>
    </div>
    <div className="local-terminal-tabs" role="tablist" aria-label={t('localTerminal')}>
      {terminals.map((terminal) => <div key={terminal.id} className={`local-terminal-tab ${activeId === terminal.id ? 'active' : ''}`}>
        <button type="button" className="local-tab-select" role="tab" aria-selected={activeId === terminal.id} onClick={() => setActiveId(terminal.id)}>
          {kindLabel[terminal.kind]}{terminal.kind === 'wsl' ? ` · ${terminal.label.replace('WSL · ', '')}` : ''}
        </button>
        <button type="button" className="local-tab-close" aria-label={t('closeLabel', terminal.label)} title={t('closeLabel', terminal.label)} onClick={() => closeTerminal(terminal.id)}><Icon name="close" size={10} /></button>
      </div>)}
    </div>
    <div className="terminal-body local-terminal-body">
      {terminals.length === 0 ? <div className="terminal-empty">
        <div className="empty-symbol"><Icon name="terminal" size={40} /></div>
        <h2>{t('chooseLocalTerminal')}</h2>
        <p>{t('localTerminalHint')}</p>
      </div> : terminals.map((terminal) => <div className="local-terminal-pane" key={terminal.id} style={{ display: activeId === terminal.id ? undefined : 'none' }}>
        <Suspense fallback={<div className="terminal-loading">{t('loadingLocalRenderer')}</div>}>
          <LocalTerminalPane id={terminal.id} active={activeId === terminal.id} language={language} onStatus={onStatus} />
        </Suspense>
      </div>)}
    </div>
  </section>
})
