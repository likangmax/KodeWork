import { useCallback, useEffect, useState } from 'react'
import type { Action, Host, Project, Run, RunOutcome } from '../api'
import { actionDelete, actionList, actionSave, isDesktop, projectDelete, projectList, projectSave, runAction, runList, runReconcile } from '../api'
import type { Translator } from '../i18n'
import type { HostResponseScope } from '../runtime/hostResponseScope'

type Options = {
  selected: Host | null
  selectedId: string | null
  phase: 'idle' | 'connecting' | 'ready' | 'failed'
  activeTab: 'terminal' | 'local' | 'files' | 'preview' | 'actions'
  hostScope: HostResponseScope
  setMessage: (text: string) => void
  t: Translator
}

/** Renderer-owned project forms and run views; native Rust remains authoritative. */
export function useWorkspaceTasks({ selected, selectedId, phase, activeTab, hostScope, setMessage, t }: Options) {
  const [projects, setProjects] = useState<Project[]>([])
  const [actionsByProject, setActionsByProject] = useState<Record<string, Action[]>>({})
  const [projectDraft, setProjectDraft] = useState<Project | null>(null)
  const [actionDraft, setActionDraft] = useState<Action | null>(null)
  const [runResult, setRunResult] = useState<RunOutcome | null>(null)
  const [runs, setRuns] = useState<Run[]>([])
  const [actionBusy, setActionBusy] = useState(false)
  const [confirmAction, setConfirmAction] = useState<Action | null>(null)

  // ---- workspace controls ----
  useEffect(() => {
    if (!isDesktop() || !selectedId || phase !== 'ready') return
    let active = true
    const isCurrent = hostScope.accepts(selectedId)
    const applyRuns = (items: Run[]) => { if (active && isCurrent()) setRuns(items) }
    void projectList(selectedId).then((items) => { if (active && isCurrent()) setProjects(items) }).catch(() => {})
    void runReconcile(selectedId)
      .then(() => active && isCurrent() ? runList(undefined, 50, selectedId) : null)
      .then((items) => { if (items) applyRuns(items) })
      .catch(() => {})
    if (activeTab === 'actions') void runList(undefined, 50, selectedId).then(applyRuns).catch(() => {})
    return () => { active = false }
  }, [selectedId, activeTab, phase, hostScope])

  const refreshActions = useCallback(async (projectId: string, hostId = selectedId) => {
    if (!hostId) return
    const isCurrent = hostScope.accepts(hostId)
    try {
      const actions = await actionList(projectId)
      if (isCurrent()) setActionsByProject((map) => ({ ...map, [projectId]: actions }))
    } catch { /* transient */ }
  }, [hostScope, selectedId])

  useEffect(() => {
    if (!selectedId) return
    let active = true
    const isCurrent = hostScope.accepts(selectedId)
    for (const project of projects) {
      if (project.host_id !== selectedId) continue
      void actionList(project.id)
        .then((actions) => { if (active && isCurrent()) setActionsByProject((map) => ({ ...map, [project.id]: actions })) })
        .catch(() => { /* transient */ })
    }
    return () => { active = false }
  }, [projects, selectedId, hostScope])

  const onProjectSave = async () => {
    if (!projectDraft || !selectedId) return
    const hostId = selectedId
    const isCurrent = hostScope.accepts(hostId)
    try {
      await projectSave(projectDraft)
      if (!isCurrent()) return
      const updated = await projectList(hostId)
      if (!isCurrent()) return
      setProjects(updated)
      setProjectDraft(null)
    } catch (error) {
      if (isCurrent()) setMessage(t('projectSaveFailed', String(error)))
    }
  }

  const onActionSave = async () => {
    if (!actionDraft || !selectedId) return
    const hostId = selectedId
    const isCurrent = hostScope.accepts(hostId)
    try {
      const action = actionDraft.mode === 'Quick'
        ? actionDraft
        : { ...actionDraft, timeout_ms: null }
      await actionSave(action)
      if (!isCurrent()) return
      await refreshActions(action.project_id, hostId)
      if (isCurrent()) setActionDraft(null)
    } catch (error) {
      if (isCurrent()) setMessage(t('actionSaveFailed', String(error)))
    }
  }

  const onRunAction = async (action: Action) => {
    if (!selected) return
    // The backend independently recomputes the level. Review and Always
    // actions need the same explicit confirmation path as Dangerous actions.
    if (action.confirmation === 'Always' || action.danger_level !== 'Safe') {
      setConfirmAction(action)
      return
    }
    void executeAction(action, false)
  }

  const executeAction = async (action: Action, confirmed: boolean) => {
    if (!selected) return
    const hostId = selected.id
    const isCurrent = hostScope.accepts(hostId)
    setActionBusy(true)
    try {
      const outcome = await runAction(hostId, action, confirmed)
      if (!isCurrent()) return
      setRunResult(outcome)
      void runList(undefined, 50, hostId).then((items) => { if (isCurrent()) setRuns(items) }).catch(() => {})
      const resultMessage = outcome.disposition === 'Completed'
        ? (outcome.exit_code === 0
          ? t('actionCompleted')
          : t('actionFailedExitCode', String(outcome.exit_code ?? 'unknown')))
        : outcome.disposition === 'BackgroundStarted'
          ? t('backgroundTaskStarted')
          : t('commandSentToTerminal')
      setMessage(resultMessage + (outcome.output_bytes > 400 ? t('outputTruncatedSuffix') : ''))
    } catch (error) {
      if (isCurrent()) setMessage(t('actionFailed', String(error)))
    } finally {
      if (isCurrent()) setActionBusy(false)
    }
  }

  const onProjectDelete = async (project: Project) => {
    const isCurrent = hostScope.accepts(project.host_id)
    if (!isCurrent()) return
    try {
      await projectDelete(project.id)
      if (!isCurrent()) return
      setProjects((items) => items.filter((item) => item.id !== project.id))
      setActionsByProject((map) => {
        const next = { ...map }
        delete next[project.id]
        return next
      })
    } catch (error) {
      if (isCurrent()) setMessage(t('deleteFailed', String(error)))
    }
  }

  const onActionDelete = async (project: Project, action: Action) => {
    const isCurrent = hostScope.accepts(project.host_id)
    if (!isCurrent()) return
    try {
      await actionDelete(action.id)
      if (isCurrent()) await refreshActions(project.id, project.host_id)
    } catch (error) {
      if (isCurrent()) setMessage(t('deleteFailed', String(error)))
    }
  }

  const resetTasks = () => {
    setProjects([])
    setActionsByProject({})
    setRuns([])
    setRunResult(null)
    setActionBusy(false)
    setProjectDraft(null)
    setActionDraft(null)
    setConfirmAction(null)
  }

  return {
    projects, actionsByProject, projectDraft, setProjectDraft, actionDraft, setActionDraft,
    runResult, setRunResult, runs, actionBusy, confirmAction, setConfirmAction,
    onProjectSave, onActionSave, onProjectDelete, onActionDelete, onRunAction, executeAction, resetTasks,
  }
}
