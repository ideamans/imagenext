/**
 * ```d2 fenced blocks → SVG diagrams, rendered at build time with the d2 CLI and the TALA layout engine (bundled and open
 * source since d2 0.9), which balances width and height instead of stacking layers.
 *
 *   ```d2 How a request is served          ← the rest of the info string is the alt text
 *   client -> server: GET /a.jpg
 *   ```
 *
 * `layout=elk` (or `dagre`) after `d2` overrides the engine for one diagram, e.g.
 * rows of left-to-right flows, where TALA's balancing is not what you want.
 *
 * Two SVGs are produced per diagram (light and dark theme) and shown according
 * to the site's color mode. They are written to `docs/public/diagrams/d2/`
 * under a content hash and committed, so building the site needs the d2 CLI only
 * when a diagram changes. Files no diagram uses any more are removed at the end
 * of `vitepress build` (see `pruneD2`).
 */
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import type MarkdownIt from 'markdown-it'

const DOCS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..')
const OUT_DIR = path.join(DOCS, 'public/diagrams/d2')
const URL_BASE = '/diagrams/d2'

/** Rendering options. Changing them changes every hash (all diagrams re-render). */
const LAYOUT = 'tala'
const THEMES = { light: '0', dark: '200' } as const // Neutral default / Dark Mauve
const PAD = '16'

const used = new Set<string>()

function render(source: string, theme: string, out: string, layout: string) {
  try {
    execFileSync('d2', ['--layout', layout, '--theme', theme, '--pad', PAD, '-', out], {
      input: source,
      stdio: ['pipe', 'ignore', 'pipe'],
    })
  } catch (e: any) {
    const why = e?.code === 'ENOENT' ? 'the d2 CLI is not installed (https://d2lang.com)' : String(e?.stderr ?? e)
    throw new Error(`d2 diagram could not be rendered: ${why}\n--- source ---\n${source}`)
  }
}

function svgFor(source: string, mode: keyof typeof THEMES, layout: string): string {
  const hash = createHash('sha1')
    .update([layout, THEMES[mode], PAD, source].join('\n'))
    .digest('hex')
    .slice(0, 16)
  const name = `${hash}-${mode}.svg`
  used.add(name)
  const file = path.join(OUT_DIR, name)
  if (!fs.existsSync(file)) {
    fs.mkdirSync(OUT_DIR, { recursive: true })
    render(source, THEMES[mode], file, layout)
  }
  return `${URL_BASE}/${name}`
}

const escape = (s: string) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;')

export function d2Plugin(md: MarkdownIt) {
  const fence = md.renderer.rules.fence!
  md.renderer.rules.fence = (tokens, idx, options, env, self) => {
    const token = tokens[idx]
    const [lang, ...rest] = token.info.trim().split(/\s+/)
    if (lang !== 'd2') return fence(tokens, idx, options, env, self)
    let layout = LAYOUT
    const words = rest.filter((w) => {
      const m = w.match(/^layout=(tala|elk|dagre)$/)
      if (m) layout = m[1]
      return !m
    })
    const alt = escape(words.join(' ') || 'Diagram')
    const light = svgFor(token.content, 'light', layout)
    const dark = svgFor(token.content, 'dark', layout)
    return (
      `<figure class="d2-diagram">` +
      // Each image links to its SVG, so a large diagram can be opened at full size.
      `<a class="d2-light" href="${light}" target="_blank" rel="noopener"><img src="${light}" alt="${alt}" loading="lazy"></a>` +
      `<a class="d2-dark" href="${dark}" target="_blank" rel="noopener"><img src="${dark}" alt="${alt}" loading="lazy"></a>` +
      `</figure>\n`
    )
  }
}

/** Removes generated SVGs that no diagram references (call after a full build). */
export function pruneD2() {
  if (!fs.existsSync(OUT_DIR) || used.size === 0) return
  for (const f of fs.readdirSync(OUT_DIR)) {
    if (/^[0-9a-f]{16}-(light|dark)\.svg$/.test(f) && !used.has(f)) fs.rmSync(path.join(OUT_DIR, f))
  }
}
