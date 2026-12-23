/// Returned by callApi when a request failed and the error was already shown
/// to the user; callers only need to stop, never to read the reason.
export const API_FAILED = Symbol('api-failed')
