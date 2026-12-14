import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

function read(relative: string): string {
  return readFileSync(fileURLToPath(new URL(relative, import.meta.url)), 'utf8')
}

const tokensCss = read('./tokens.css')
const componentsCss = read('./components.css')
const designDoc = read('../../../../docs/architecture/design-language.md')

function tokenNames(css: string): string[] {
  const names: string[] = []
  for (const match of css.matchAll(/(--fd-[a-z0-9_-]+)\s*:/g)) {
    const name = match[1]
    if (name !== undefined) {
      names.push(name)
    }
  }
  return [...new Set(names)]
}

function sourceFiles(directory: string): string[] {
  const paths: string[] = []
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name)
    if (entry.isDirectory()) {
      paths.push(...sourceFiles(path))
    } else if (entry.name.endsWith('.vue') || entry.name.endsWith('.css')) {
      paths.push(path)
    }
  }
  return paths
}

// No retired-token whitelist: every token the design document lists must
// be defined in tokens.css. (--fd-sidebar-width-collapsed and
// --fd-duration-base were removed from both the doc and tokens.css; if a
// token is ever defined but unused, the var() reference test below fails.)

describe('design tokens', () => {
  it('defines every colour, shape and motion token the design document lists', () => {
    const defined = new Set(tokenNames(tokensCss))
    const documented: string[] = []
    for (const match of designDoc.matchAll(/`(--fd-[a-z0-9_-]+)`/g)) {
      const name = match[1]
      if (name !== undefined) {
        documented.push(name)
      }
    }
    expect(documented.length).toBeGreaterThan(20)
    const missing = [...new Set(documented)]
      .filter((name) => !defined.has(name))
    expect(missing).toEqual([])
    const undocumented = [...defined].filter((name) => !new Set(documented).has(name))
    expect(undocumented, 'tokens defined but absent from the design document').toEqual([])
  })

  it('overrides the same token names in every theme', () => {
    const darkBlock = tokensCss.match(/:root \{([\s\S]*?)\n\}/)
    expect(darkBlock, 'missing :root token block').not.toBeNull()
    const allTokens = new Set(darkBlock?.[1]?.match(/--fd-[a-z0-9_-]+(?=\s*:)/g) ?? [])
    // Shape, motion and metric tokens are theme-independent; only colours are
    // restated, so the guard must not demand a row height in every theme.
    const colourTokens = [...allTokens].filter(
      (name) => !/^--fd-(font|line|space|radius|border-width|accent-border-width|sidebar|duration|ease|row-height|icon-size|content-max|content-workspace-max|siderail)/.test(name),
    )
    expect(colourTokens.length).toBeGreaterThan(10)
    for (const theme of ['eye', 'light']) {
      const block = tokensCss.match(new RegExp(`:root\\[data-theme='${theme}'\\] \\{([\\s\\S]*?)\\n\\}`))
      expect(block, `missing ${theme} theme block`).not.toBeNull()
      const overridden = new Set(block?.[1]?.match(/--fd-[a-z0-9_-]+(?=\s*:)/g) ?? [])
      const missing = colourTokens.filter((name) => !overridden.has(name))
      expect(missing, `${theme} theme is missing colour tokens`).toEqual([])
    }
  })

  it('keeps hard-coded colours out of all stylesheets and SFC styles', () => {
    // Strip comments, then scan every stylesheet plus every <style> block in
    // the SFCs: a raw colour in any file drifts from the token palette, and
    // the drawer/dialog backdrops were exactly such a blind spot.
    const strippedParts: string[] = []
    const collect = (css: string) => {
      strippedParts.push(css.replace(/\/\*[\s\S]*?\*\//g, ''))
    }
    collect(componentsCss)
    collect(read('./settings.css'))
    collect(read('./home.css'))
    const srcDir = join(fileURLToPath(import.meta.url), '..', '..')
    for (const path of sourceFiles(srcDir)) {
      if (path.endsWith('.vue')) {
        const vue = readFileSync(path, 'utf8')
        for (const match of vue.matchAll(/<style[\s\S]*?<\/style>/g)) {
          collect(match[0])
        }
      }
    }
    const stripped = strippedParts.join('\n')
    const hex: string[] = []
    for (const match of stripped.matchAll(/#[0-9a-fA-F]{3,8}\b/g)) {
      const value = match[0]
      if (value !== undefined) {
        hex.push(value)
      }
    }
    expect(hex).toEqual([])
    // rgba() with a literal channel is never allowed outside tokens.css:
    // transparency must go through a colour token (--fd-backdrop etc.).
    const rgba = [...stripped.matchAll(/rgba?\(\s*\d/g)]
    expect(rgba.length).toBe(0)
  })

  it('uses font-weight tokens instead of bare numeric weights in all stylesheets', () => {
    const strippedParts: string[] = []
    const collect = (css: string) => {
      strippedParts.push(css.replace(/\/\*[\s\S]*?\*\//g, ''))
    }
    collect(componentsCss)
    collect(read('./settings.css'))
    collect(read('./home.css'))
    const srcDir = join(fileURLToPath(import.meta.url), '..', '..')
    for (const path of sourceFiles(srcDir)) {
      if (path.endsWith('.vue')) {
        const vue = readFileSync(path, 'utf8')
        for (const match of vue.matchAll(/<style[\s\S]*?<\/style>/g)) {
          collect(match[0])
        }
      }
    }
    const stripped = strippedParts.join('\n')
    // `var(--fd-font-weight-strong)` etc. are allowed; only literal numbers
    // bypass the design token and drift away from the single source of truth.
    const bareWeights = [...stripped.matchAll(/font-weight:\s*\d+/g)].map((match) => match[0])
    expect(bareWeights).toEqual([])
  })

  it('references every defined token with var() in a Vue component or stylesheet', () => {
    const defined = new Set(tokenNames(tokensCss))
    const referenced = new Set<string>()
    const src = join(fileURLToPath(import.meta.url), '..', '..')
    for (const path of sourceFiles(src)) {
      const source = readFileSync(path, 'utf8')
      for (const match of source.matchAll(/var\(\s*(--fd-[a-z0-9_-]+)/g)) {
        const name = match[1]
        if (name !== undefined) {
          referenced.add(name)
        }
      }
    }
    const unreferenced = [...defined].filter((name) => !referenced.has(name))
    expect(unreferenced, 'tokens defined but never used with var()').toEqual([])
    const undefinedReferences = [...referenced].filter((name) => !defined.has(name))
    expect(undefinedReferences, 'var() references without a token definition').toEqual([])
  })
})
