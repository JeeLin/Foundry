import type { ApiError } from './api'

/// A readable reason for a failed request, or the caller's fallback when the
/// error carries no usable detail.
export function errorMessage(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message) return error.message
  if (typeof error !== 'object' || !error) return fallback
  const candidate = error as Partial<ApiError>
  const detail = typeof candidate.message === 'string' ? candidate.message.trim() : ''
  return typeof candidate.status === 'number' && detail ? detail : fallback
}

/// True when the request was rejected because the web session is no longer
/// valid; callers then offer renewal instead of a generic failure message.
export function isUnauthorized(error: unknown): boolean {
  return typeof error === 'object' && error !== null && (error as Partial<ApiError>).status === 401
}
