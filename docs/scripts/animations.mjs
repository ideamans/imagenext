// The component diagram of each form (flat-animation skill, ~/.claude/skills/flat-animation).
//   bun scripts/animations.mjs            write the HTML wrappers, then render stills to public/figures/
//   bun scripts/animations.mjs --html     only the wrappers
// Sources: public/animations/src/map.js (every form, both languages; the HTML's data-work picks one) and src/common.js.
// Stills: public/figures/<lang>/<work>/<scene>-<nn>.webp (1600 px wide), referenced by the form overviews.
import { execFileSync } from 'node:child_process'
import { mkdirSync, readdirSync, rmSync, writeFileSync, readFileSync } from 'node:fs'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { homedir } from 'node:os'

const DOCS = join(dirname(fileURLToPath(import.meta.url)), '..')
const ANIM = join(DOCS, 'public', 'animations')
const FA = join(homedir(), '.claude', 'skills', 'flat-animation', 'scripts')

const WORKS = [
  ['watch', 'map', { ja: '監視サービスの構成', en: 'Watch: how it fits together' }],
  ['batch', 'map', { ja: 'バッチ処理の構成', en: 'Batch: how it fits together' }],
  ['server', 'map', { ja: 'Web サーバー（imagenext-server）の構成', en: 'imagenext-server: how it fits together' }],
  ['php', 'map', { ja: 'PHP（レンタルサーバー）の構成', en: 'PHP: how it fits together' }],
  ['apache-module', 'map', { ja: 'Apache モジュールの構成', en: 'Apache module: how it fits together' }],
  ['nginx-module', 'map', { ja: 'nginx モジュールの構成', en: 'nginx module: how it fits together' }],
]
const CRUMB = { ja: 'image/next の導入形態', en: 'image/next forms' }

const html = (lang, work, src, title) => `<!doctype html>
<html lang="${lang}" data-work="${work}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Noto+Sans+JP:wght@400;700;900&display=swap" rel="stylesheet">
<link rel="stylesheet" href="../shared/flat.css">
<style>.mono { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }</style>
</head>
<body>
<div class="wrap">
  <header><h1>${title}</h1><span>${CRUMB[lang]}</span></header>
  <div class="stage">
  <svg id="stage" class="stage-svg" viewBox="0 0 1600 900" role="img" aria-label="${title}">
    <defs>
      <marker id="ah" viewBox="0 0 10 10" refX="7" refY="5" markerWidth="5" markerHeight="5" orient="auto-start-reverse">
        <path d="M0,0 L10,5 L0,10 z" fill="#9aa3b5"/>
      </marker>
    </defs>
    <g id="layers"></g>
    <g id="msg" class="fade">
      <rect id="msgBg" x="0" y="776" width="10" height="74" rx="37" fill="#1f2633"/>
      <text id="msgText" x="800" y="825" text-anchor="middle" font-size="32" font-weight="700" fill="#fff"></text>
    </g>
    <g transform="translate(36,26)">
      <rect id="badgeBg" width="170" height="64" rx="32" fill="#3e63dd"/>
      <text id="badgeText" x="85" y="43" text-anchor="middle" font-size="30" font-weight="900" fill="#fff"></text>
    </g>
  </svg>
  </div>
  <div id="player"></div>
</div>
<script src="../shared/icons.js"></script>
<script src="../shared/player.js"></script>
<script src="../src/common.js"></script>
<script src="../src/${src}.js"></script>
</body>
</html>
`

const only = process.argv.slice(2).find((a) => !a.startsWith('--'))
for (const lang of ['ja', 'en']) {
  mkdirSync(join(ANIM, lang), { recursive: true })
  for (const [work, src, title] of WORKS) writeFileSync(join(ANIM, lang, `${work}.html`), html(lang, work, src, title[lang]))
}
if (process.argv.includes('--html')) process.exit(0)

for (const lang of (process.env.LANGS || 'ja,en').split(',')) {
  execFileSync('bun', [join(FA, 'check-fonts.mjs'), lang, ...(only ? [only] : [])], { stdio: 'inherit', cwd: DOCS })
  execFileSync('bun', [join(FA, 'frames.mjs'), lang, ...(only ? [only] : []), '--no-flow'], { stdio: 'inherit', cwd: DOCS })
  const framesDir = join(ANIM, lang, 'frames')
  for (const work of readdirSync(framesDir)) {
    const out = join(DOCS, 'public', 'figures', lang, work)
    rmSync(out, { recursive: true, force: true })
    mkdirSync(out, { recursive: true })
    for (const f of readdirSync(join(framesDir, work)).filter((f) => f.endsWith('.png'))) {
      execFileSync('cwebp', ['-quiet', '-q', '85', '-resize', '1600', '0', join(framesDir, work, f), '-o', join(out, f.replace(/\.png$/, '.webp'))])
    }
    writeFileSync(join(out, 'index.json'), readFileSync(join(framesDir, work, 'index.json')))
  }
  rmSync(framesDir, { recursive: true, force: true })
}
