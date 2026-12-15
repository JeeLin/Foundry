import contract from './theme-contract.json' with { type: 'json' }

/**
 * First-frame boot script text, generated from theme-contract.json.
 *
 * This is the single implementation shared by the Vite plugin (which
 * emits it as the external theme-boot.js loaded from <head>) and
 * theme.test.ts (which executes it).
 * The test therefore guards the real artifact: deleting the
 * colorScheme line here turns the boot tests red (4b #26).
 */
export function buildThemeBootScript(): string {
  const guard = contract.themes.map((t) => `fdTheme === '${t}'`).join(' || ')
  return [
    'try {',
    `  var fdTheme = localStorage.getItem('${contract.storageKey}')`,
    `  if (${guard}) {`,
    '    document.documentElement.dataset.theme = fdTheme',
    '  }',
    '  document.documentElement.style.colorScheme =',
    '    document.documentElement.dataset.theme === \'light\' ? \'light\' : \'dark\'',
    '} catch (e) {}',
  ].join('\n')
}
