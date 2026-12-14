import type {
  DiffView,
  OutboxEntryView,
  ProjectRepoView,
  RemoteView,
  RepoCredentialView,
  SyncResultView,
} from './api'

/** The Hub's divergence token the code area surfaces verbatim. */
export const DIVERGENCE_DIVERGED = 'diverged'

const SYNC_STATES: ReadonlySet<string> = new Set(['pending', 'running', 'done', 'failed'])

/**
 * One-line hint for a sync outbox row. Known states hide the raw JSON;
 * an unknown state is shown verbatim so a new backend state can never
 * silently look like success.
 */
export function syncStateHint(entry: OutboxEntryView): string {
  if (!SYNC_STATES.has(entry.state)) {
    return `未知同步状态（${entry.state}）`
  }
  if (entry.state === 'failed' && entry.last_error !== null && entry.last_error !== '') {
    return `失败：${entry.last_error}`
  }
  return entry.state
}

/** True when a remote row reports a diverged default branch. */
export function isDiverged(remote: RemoteView): boolean {
  return remote.divergence === DIVERGENCE_DIVERGED
}

/**
 * Head action for one remote row, derived purely from its stored fields:
 * no credentials → configure first; diverged → merge hint; otherwise the
 * row is fetchable (and pushable when the policy allows).
 */
export type RemoteHeadAction = 'configure' | 'diverged' | 'fetchable'

export function remoteHeadAction(remote: RemoteView, credentialCount: number): RemoteHeadAction {
  if (credentialCount === 0) {
    return 'configure'
  }
  if (isDiverged(remote)) {
    return 'diverged'
  }
  return 'fetchable'
}

/** Whether a remote's policy allows pushing task branches to it. */
export function canPushRemote(remote: RemoteView): boolean {
  return remote.policy === 'push' || remote.policy === 'push_pull'
}

/** Whether a remote's policy allows fetching from it. */
export function canFetchRemote(remote: RemoteView): boolean {
  return remote.policy === 'pull' || remote.policy === 'push_pull'
}

/**
 * The Hub's merge hint for a diverged remote, or null when there is nothing
 * to show. The Hub produces it only for a diverged row; gating on the
 * divergence token here too keeps a future Hub that always fills the field
 * from turning the hint into noise on healthy rows.
 */
export function remoteSuggestion(remote: RemoteView): string | null {
  if (!isDiverged(remote)) {
    return null
  }
  if (remote.suggestion === null || remote.suggestion.trim() === '') {
    return null
  }
  return remote.suggestion
}

/**
 * The env-var name an operator exports before a local `git push` when the
 * task branch has diverged from its base. Pure derivation from the branch
 * name so the copy can never drift from what the diff actually shows.
 */
export function divergenceEnvName(branchName: string): string {
  return `FD_DIVERGENCE_${branchName.replace(/[^A-Za-z0-9]+/g, '_').toUpperCase()}`
}

/** Divergence warning prefix shared by the diff hint and the remote row. */
export const DIVERGENCE_NOTICE = '上游已分叉，需人工处理'

/** Diff body for the drawer: the raw unified diff, or an honest empty note. */
export function diffText(diff: DiffView | null): string {
  if (diff === null) {
    return '还没有 diff'
  }
  return diff.diff_text === '' ? '（与基线无差异）' : diff.diff_text
}

/** Divergence notice for a remote row; null hides the whole line. */
export function divergenceText(remote: RemoteView): string | null {
  if (remote.divergence === null) {
    return null
  }
  return remote.divergence === DIVERGENCE_DIVERGED ? '已分叉' : remote.divergence
}

/** Divergence line for the diff header; null hides the whole line. */
export function diffDivergenceText(diff: DiffView | null): string | null {
  if (diff === null || diff.divergence === null) {
    return null
  }
  return diff.divergence === DIVERGENCE_DIVERGED ? '已分叉' : diff.divergence
}

/** Whether the repo should be offered for creation (code area on, no repo). */
export function shouldOfferRepoCreate(hasCode: boolean, repo: ProjectRepoView | null): boolean {
  return hasCode && repo === null
}

/** Whether the remote form may submit: name + URL present, credential picked. */
export function canSubmitRemote(name: string, url: string, credentialId: string): boolean {
  return name.trim() !== '' && url.trim() !== '' && credentialId !== ''
}

/** Whether the credential form may submit. */
export function canSubmitCredential(kind: string, secret: string): boolean {
  return kind !== '' && secret !== ''
}

/** One-line summary of a credential row; the secret itself never renders. */
export function credentialSummary(credential: RepoCredentialView): string {
  const username = credential.username !== null && credential.username !== '' ? ` · ${credential.username}` : ''
  return `${credential.kind}${username} · 指纹 ${credential.fingerprint}`
}

/** Fetch/push enqueue feedback for one remote row. */
export function syncFeedback(result: SyncResultView): string {
  return `已排队（${result.outbox_id} · ${result.state}）`
}
