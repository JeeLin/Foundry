import type { ApiError } from './api'

/// A readable reason for a failed request, or the caller's fallback when the
/// error carries no usable detail.
export function errorMessage(error: unknown, fallback: string): string {
  if (typeof error !== 'object' || !error) return fallback
  const candidate = error as Partial<ApiError>
  const detail = typeof candidate.message === 'string' ? candidate.message.trim() : ''
  return typeof candidate.status === 'number' && detail ? detail : fallback
}
