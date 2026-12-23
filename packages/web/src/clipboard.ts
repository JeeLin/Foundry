/// Writes text to the clipboard and reports success. Callers own the
/// user-facing copy: this used to be a try/catch duplicated at every site.
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    return false
  }
}
