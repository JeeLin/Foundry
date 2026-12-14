import { describe, expect, it } from 'vitest'
import {
  canFetchRemote,
  canPushRemote,
  canSubmitCredential,
  canSubmitRemote,
  credentialSummary,
  diffDivergenceText,
  diffText,
  divergenceEnvName,
  divergenceText,
  isDiverged,
  remoteHeadAction,
  remoteSuggestion,
  shouldOfferRepoCreate,
  syncFeedback,
  syncStateHint,
} from './code-area'
import type { DiffView, OutboxEntryView, RemoteView, RepoCredentialView } from './api'

const remote: RemoteView = {
  remote_id: 'remote-1',
  repo_id: 'repo-1',
  name: 'origin',
  url: 'git@example.com:acme/widgets.git',
  policy: 'pull',
  is_push_default: false,
  is_pull_default: true,
  last_fetched_sha: null,
  divergence: null,
  suggestion: null,
  created_at: 1,
  updated_at: 1,
}

const outbox: OutboxEntryView = {
  outbox_id: 'outbox-1',
  kind: 'sync_remote',
  project_id: 'proj-1',
  session_id: null,
  execution_id: null,
  payload_json: '{}',
  state: 'pending',
  attempts: 0,
  last_error: null,
  next_attempt_at: null,
  idempotency_key: 'k',
}

const diff: DiffView = {
  diff_text: 'diff --git a/a b/a\n+hello\n',
  base_sha: 'base1',
  head_sha: 'head1',
  branch_name: 'fd/task-1',
  divergence: null,
}

describe('syncStateHint', () => {
  it('names each known state', () => {
    expect(syncStateHint(outbox)).toBe('pending')
    expect(syncStateHint({ ...outbox, state: 'running' })).toBe('running')
    expect(syncStateHint({ ...outbox, state: 'done' })).toBe('done')
  })

  it('surfaces the last error for a failed entry', () => {
    expect(syncStateHint({ ...outbox, state: 'failed', last_error: 'git push failed' })).toBe('失败：git push failed')
    expect(syncStateHint({ ...outbox, state: 'failed', last_error: null })).toBe('failed')
    expect(syncStateHint({ ...outbox, state: 'failed', last_error: '' })).toBe('failed')
  })

  it('flags an unknown state verbatim instead of pretending success', () => {
    expect(syncStateHint({ ...outbox, state: 'mystery' })).toBe('未知同步状态（mystery）')
  })
})

describe('remote row derivation', () => {
  it('detects divergence only for the diverged token', () => {
    expect(isDiverged(remote)).toBe(false)
    expect(isDiverged({ ...remote, divergence: 'diverged' })).toBe(true)
    expect(isDiverged({ ...remote, divergence: 'ok' })).toBe(false)
  })

  it('picks the head action: configure, then diverged, then fetchable', () => {
    expect(remoteHeadAction(remote, 0)).toBe('configure')
    expect(remoteHeadAction(remote, 2)).toBe('fetchable')
    expect(remoteHeadAction({ ...remote, divergence: 'diverged' }, 0)).toBe('configure')
    expect(remoteHeadAction({ ...remote, divergence: 'diverged' }, 1)).toBe('diverged')
  })

  it('maps policy to fetch/push capability', () => {
    expect(canFetchRemote(remote)).toBe(true)
    expect(canPushRemote(remote)).toBe(false)
    expect(canFetchRemote({ ...remote, policy: 'push' })).toBe(false)
    expect(canPushRemote({ ...remote, policy: 'push' })).toBe(true)
    expect(canFetchRemote({ ...remote, policy: 'push_pull' })).toBe(true)
    expect(canPushRemote({ ...remote, policy: 'push_pull' })).toBe(true)
    expect(canFetchRemote({ ...remote, policy: 'odd' })).toBe(false)
    expect(canPushRemote({ ...remote, policy: 'odd' })).toBe(false)
  })

  it('labels remote divergence and passes unknown tokens through verbatim', () => {
    expect(divergenceText(remote)).toBeNull()
    expect(divergenceText({ ...remote, divergence: 'diverged' })).toBe('已分叉')
    expect(divergenceText({ ...remote, divergence: 'behind' })).toBe('behind')
  })

  it('derives the divergence env name from the branch', () => {
    expect(divergenceEnvName('fd/task-1')).toBe('FD_DIVERGENCE_FD_TASK_1')
  })

  it('shows the Hub suggestion only on a diverged row that carries one', () => {
    expect(remoteSuggestion(remote)).toBeNull()
    expect(
      remoteSuggestion({ ...remote, divergence: 'diverged', suggestion: 'git fetch origin' }),
    ).toBe('git fetch origin')
    expect(
      remoteSuggestion({ ...remote, divergence: 'diverged', suggestion: null }),
    ).toBeNull()
    expect(
      remoteSuggestion({ ...remote, divergence: 'diverged', suggestion: '   ' }),
    ).toBeNull()
    expect(
      remoteSuggestion({ ...remote, divergence: 'ok', suggestion: 'git fetch origin' }),
    ).toBeNull()
  })
})

describe('diff derivation', () => {
  it('falls back honestly when there is no diff yet', () => {
    expect(diffText(null)).toBe('还没有 diff')
    expect(diffText({ ...diff, diff_text: '' })).toBe('（与基线无差异）')
    expect(diffText(diff)).toContain('+hello')
  })

  it('labels divergence and hides the line otherwise', () => {
    expect(diffDivergenceText(null)).toBeNull()
    expect(diffDivergenceText(diff)).toBeNull()
    expect(diffDivergenceText({ ...diff, divergence: 'ok' })).toBe('ok')
    expect(diffDivergenceText({ ...diff, divergence: 'diverged' })).toBe('已分叉')
  })
})

describe('forms and summaries', () => {
  it('offers repo creation only when the code area is on and no repo exists', () => {
    expect(shouldOfferRepoCreate(true, null)).toBe(true)
    expect(shouldOfferRepoCreate(false, null)).toBe(false)
    expect(shouldOfferRepoCreate(true, {
      repo_id: 'repo-1', project_id: 'proj-1', storage_path: '/srv/r', default_branch: 'main', created_at: 1,
    })).toBe(false)
  })

  it('gates the remote form on name, url and a picked credential', () => {
    expect(canSubmitRemote('origin', 'https://example.com/r.git', 'cred-1')).toBe(true)
    expect(canSubmitRemote('', 'https://example.com/r.git', 'cred-1')).toBe(false)
    expect(canSubmitRemote('origin', ' ', 'cred-1')).toBe(false)
    expect(canSubmitRemote('origin', 'https://example.com/r.git', '')).toBe(false)
  })

  it('gates the credential form on kind and secret', () => {
    expect(canSubmitCredential('token', 's3cret')).toBe(true)
    expect(canSubmitCredential('', 's3cret')).toBe(false)
    expect(canSubmitCredential('token', '')).toBe(false)
  })

  it('summarizes a credential without ever rendering the secret', () => {
    const credential: RepoCredentialView = {
      credential_id: 'cred-1', repo_id: 'repo-1', kind: 'token', username: 'acme-bot',
      fingerprint: 'ab12cd', created_at: 1,
    }
    expect(credentialSummary(credential)).toBe('token · acme-bot · 指纹 ab12cd')
    expect(credentialSummary({ ...credential, username: null })).toBe('token · 指纹 ab12cd')
  })

  it('reports the queued sync result', () => {
    expect(syncFeedback({ outbox_id: 'outbox-9', state: 'pending' })).toBe('已排队（outbox-9 · pending）')
  })
})
