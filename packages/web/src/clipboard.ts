/// Writes text to the clipboard and reports success. The async Clipboard API
/// only exists in secure contexts, so a self-hosted Hub on plain HTTP falls
/// back to a temporary selection copy instead of failing outright.
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    // Non-secure origins (plain HTTP on a LAN) or denied permission.
  }
  try {
    const area = document.createElement('textarea')
    area.value = text
    area.setAttribute('readonly', '')
    area.style.position = 'fixed'
    area.style.opacity = '0'
    document.body.appendChild(area)
    try {
      area.select()
      return document.execCommand('copy')
    } finally {
      document.body.removeChild(area)
    }
  } catch {
    return false
  }
}
