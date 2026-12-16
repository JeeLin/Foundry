/** Discrete update stages only: no invented percentage or animated progress. */
export const UPDATE_PHASE_PRESENTATION: Readonly<Record<string, { label: string, className: string }>> = {
  requested: { label: '检查更新中', className: 'fd-update-phase--active' },
  downloading: { label: '下载中', className: 'fd-update-phase--active' },
  verifying: { label: '校验中', className: 'fd-update-phase--active' },
  replacing: { label: '替换中', className: 'fd-update-phase--active' },
  committed: { label: '已是最新', className: 'fd-update-phase--committed' },
  rolling_back: { label: '回滚中', className: 'fd-update-phase--rollback' },
  rolled_back: { label: '已回滚', className: 'fd-update-phase--rollback' },
  failed: { label: '更新失败', className: 'fd-update-phase--error' },
  error: { label: '错误', className: 'fd-update-phase--error' },
}
