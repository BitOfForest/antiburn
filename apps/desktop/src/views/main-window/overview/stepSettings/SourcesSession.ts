import {
  getConsentDiagnostics,
  getFolderPermissions,
  recheckFolderPermissions,
  refreshRepositories,
} from "../../../../lib/ipc"
import type { FolderPermissions } from "../../../../lib/types/repository"

const emptyPermissions: FolderPermissions = { deferred: [], granted: [], supported: false }

/** Observe local folder permissions for the Settings recovery actions. */
export class SourcesSession {
  private permissions = emptyPermissions
  private listeners = new Set<() => void>()
  private readId = 0

  getSnapshot = () => this.permissions

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    if (this.listeners.size === 1) void this.loadPermissions()
    return () => {
      this.listeners.delete(listener)
      if (this.listeners.size === 0) ++this.readId
    }
  }

  private async loadPermissions() {
    const id = ++this.readId
    const next = await getFolderPermissions().catch(() => null)
    if (!next || id !== this.readId) return
    this.permissions = next
    for (const listener of this.listeners) listener()
  }

  /** Rebuild local discovery after a grant, then read the current permission list. */
  refresh = async () => {
    await refreshRepositories().catch(() => [])
    await this.loadPermissions()
  }

  /** Check access granted through System Settings. Rebuild discovery if access changed. */
  recheck = async () => {
    const found = await recheckFolderPermissions().catch(() => [])
    if (found.length > 0) await this.refresh()
    else await this.loadPermissions()
  }

  /** Copy folder access checks for a bug report. */
  copyDiagnostics = async () => {
    const probes = await getConsentDiagnostics().catch(() => [])
    const text = probes
      .map(({ outcome, elapsedMs, target }) => `${outcome}\t${elapsedMs}ms\t${target}`)
      .join("\n")
    await navigator.clipboard.writeText(text || "No folder-access probes this run.")
  }
}
