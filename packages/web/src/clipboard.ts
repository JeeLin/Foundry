/**
 * Copy text to the clipboard across secure and insecure contexts.
 *
 * `navigator.clipboard` only exists in secure contexts, so an HTTP-served
 * page used to fail every copy. The fallback pastes into a temporary
 * textarea and runs the legacy `execCommand('copy')`; when even that is
 * unavailable the textarea stays in the DOM with its text selected so the
 * user can finish the copy manually (callers surface that state).
 */
export type CopyTextResult = 'clipboard' | 'fallback' | 'selected' | 'failed'

/** The textarea left selected by a previous 'selected' result, if any. */
let selectedFallback: HTMLTextAreaElement | undefined

function clearSelectedFallback(): void {
  selectedFallback?.remove()
  selectedFallback = undefined
}

/** Run the legacy copy on a prepared textarea; false when the browser refuses. */
function execCopy(textarea: HTMLTextAreaElement): boolean {
  if (typeof document.execCommand !== 'function') {
    return false
  }
  textarea.select()
  try {
    return document.execCommand('copy')
  } catch {
    return false
  }
}

export async function copyText(text: string): Promise<CopyTextResult> {
  clearSelectedFallback()

  const clipboard = navigator.clipboard
  if (clipboard !== undefined && typeof clipboard.writeText === 'function') {
    try {
      await clipboard.writeText(text)
      return 'clipboard'
    } catch {
      // Permission denied or a non-secure context: fall through to the textarea.
    }
  }

  let textarea: HTMLTextAreaElement
  try {
    textarea = document.createElement('textarea')
  } catch {
    return 'failed'
  }
  textarea.value = text
  textarea.readOnly = true
  textarea.setAttribute('aria-hidden', 'true')
  textarea.style.position = 'fixed'
  textarea.style.opacity = '0'
  document.body.appendChild(textarea)

  if (execCopy(textarea)) {
    textarea.remove()
    return 'fallback'
  }

  // Last resort: keep the text selected so the user can press Ctrl+C.
  textarea.select()
  selectedFallback = textarea
  return 'selected'
}
