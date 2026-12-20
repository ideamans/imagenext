// image/next の構成図（ja・en の両方から読む）。どのコンポーネントの間をどのデータが流れるかを1枚で見せる。
// 処理の順序の細部は各ページの「詳しい流れ」（D2 のシーケンス図）が受け持つので、ここでは描かない。
// 作品ごとの中身は src/map.js（data-work で形態を選ぶ）。製品の動作は docs/<lang>/<形態>/index.md に合わせる。
window.INX = (() => {
  const LANG = document.documentElement.lang === 'en' ? 'en' : 'ja'
  const $ = (id) => document.getElementById(id)
  const { ease, span } = FlatPlayer
  const C = { BLUE: '#3e63dd', GREEN: '#12a594', ORANGE: '#d97706', RED: '#e5484d', INK: '#1f2633', MUTED: '#6b7385', LINE: '#d5dae5', PURPLE: '#8e4ec6', FAINT: '#9aa3b5' }
  const FS = 24 // 矢印の札の文字
  const op = (id, v) => { const e = typeof id === 'string' ? $(id) : id; if (e) e.setAttribute('opacity', v) }
  const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;')
  const icon = (name, x, y, s, c) => `<g data-icon="${name}" data-box="${x} ${y} ${s} ${s}"><rect x="${x + s * 0.1}" y="${y + s * 0.1}" width="${s * 0.8}" height="${s * 0.8}" rx="${s * 0.2}" fill="${c}"/></g>`
  // 文字の幅の見積もり（札の地の幅に使う。フォントの読み込みを待たずに決まるように）
  const width = (s, fs = FS) => [...s].reduce((w, ch) => w + (ch.charCodeAt(0) < 128 ? 0.6 : 1) * fs, 0)

  // コンポーネント：アイコン・名前・補足。ours は image/next の部品（青い太枠）
  function box({ x, y, w, h, ic, label, sub = '', ours = false }) {
    const cx = x + w / 2
    const color = ours ? C.BLUE : C.MUTED
    const subs = sub ? sub.split('\n') : []
    const iy = y + 22
    return `<g>
      <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="24" fill="#fff" stroke="${color}" stroke-width="${ours ? 8 : 4}"/>
      ${icon(ic, cx - 50, iy, 100, color)}
      <text x="${cx}" y="${iy + 142}" text-anchor="middle" font-size="30" font-weight="900" fill="${C.INK}">${esc(label)}</text>
      ${subs.map((s, i) => `<text x="${cx}" y="${iy + 182 + i * 32}" text-anchor="middle" font-size="24" font-weight="700" fill="${ours ? C.BLUE : C.MUTED}">${esc(s)}</text>`).join('')}
    </g>`
  }
  // ファイルの置き場：題と、形式の札の付いた行（オリジナル・WebP 版など）
  const KIND = { jpeg: [C.ORANGE, 'JPEG'], webp: [C.GREEN, 'WebP'] }
  function store({ x, y, w, h, title, rows }) {
    const cx = x + w / 2
    const top = y + h / 2 - (rows.length * 88 - 16) / 2 + 26
    return `<g>
      <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="24" fill="#f6f7fb" stroke="${C.MUTED}" stroke-width="4"/>
      <text x="${cx}" y="${y + 50}" text-anchor="middle" font-size="28" font-weight="900" fill="${C.INK}">${esc(title)}</text>
      ${rows.map(([kind, name], i) => {
        const ry = top + i * 88
        const [c, l] = KIND[kind]
        return `<rect x="${x + 20}" y="${ry}" width="${w - 40}" height="72" rx="14" fill="#fff" stroke="${C.LINE}" stroke-width="3"/>
          <rect x="${x + 30}" y="${ry + 12}" width="92" height="48" rx="10" fill="${c}"/>
          <text x="${x + 76}" y="${ry + 45}" text-anchor="middle" font-size="22" font-weight="900" fill="#fff">${l}</text>
          <text x="${x + 136}" y="${ry + 46}" font-size="24" font-weight="700" fill="${C.INK}">${esc(name)}</text>`
      }).join('')}
    </g>`
  }
  // 囲み（同じフォルダ・同じプログラムに入っている部品をまとめる）。名前は下の辺に置く（上の辺は矢印が通る）
  const group = ({ x, y, w, h, label }) => `<g>
    <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="30" fill="none" stroke="${C.BLUE}" stroke-width="4" stroke-dasharray="14 10"/>
    <rect x="${x + 28}" y="${y + h - 20}" width="${width(label) + 28}" height="40" rx="12" fill="#fff"/>
    <text x="${x + 42}" y="${y + h + 9}" font-size="24" font-weight="900" fill="${C.BLUE}">${esc(label)}</text>
  </g>`

  // 矢印：pts の折れ線。step が同じものは一緒に出る。label は \n で改行、at はその中心
  function arrow(id, { pts, color = C.BLUE, dashed = false, label = '', at }) {
    const d = pts.map((p, i) => `${i ? 'L' : 'M'}${p[0]},${p[1]}`).join(' ')
    const lines = label ? label.split('\n') : []
    const lw = Math.max(0, ...lines.map((s) => width(s))) + 28
    const lh = lines.length * 32 + 12
    return `<g id="${id}" opacity="0">
      <path d="${d}" fill="none" stroke="${color}" stroke-width="6" stroke-linejoin="round" ${dashed ? 'stroke-dasharray="14 10"' : ''} marker-end="url(#ah-${color.slice(1)})"/>
      ${lines.length ? `<rect x="${at[0] - lw / 2}" y="${at[1] - lh / 2}" width="${lw}" height="${lh}" rx="12" fill="#fff" stroke="${color}" stroke-width="3"/>
      ${lines.map((s, i) => `<text x="${at[0]}" y="${at[1] - lh / 2 + 34 + i * 32}" text-anchor="middle" font-size="${FS}" font-weight="900" fill="${color}">${esc(s)}</text>`).join('')}` : ''}
      <circle id="${id}D" r="14" fill="${color}" stroke="#fff" stroke-width="4" opacity="0"/>
    </g>`
  }
  function at(pts, u) {
    const seg = pts.slice(1).map((q, i) => Math.hypot(q[0] - pts[i][0], q[1] - pts[i][1]))
    let d = u * seg.reduce((a, b) => a + b, 0)
    for (let i = 0; i < seg.length; i++) {
      if (d <= seg[i] || i === seg.length - 1) {
        const r = seg[i] ? Math.min(1, d / seg[i]) : 1
        return [pts[i][0] + (pts[i + 1][0] - pts[i][0]) * r, pts[i][1] + (pts[i + 1][1] - pts[i][1]) * r]
      }
      d -= seg[i]
    }
    return pts.at(-1)
  }

  // 1枚の構成図。arrows は step の順に現れ、印が線に沿って1回流れる。最後は全部の矢印が止まった絵（静止画）
  const STEP = 1.1
  function diagram(key, { boxes = [], stores = [], groups = [], arrows }) {
    const steps = Math.max(...arrows.map((a) => a.step))
    let svg = `<g data-show="${key}">`
    groups.forEach((g) => { svg += group(g) })
    boxes.forEach((b) => { svg += box(b) })
    stores.forEach((s) => { svg += store(s) })
    arrows.forEach((a, i) => { svg += arrow(`${key}A${i}`, a) })
    svg += '</g>'
    function render(t) {
      arrows.forEach((a, i) => {
        const t0 = 0.6 + (a.step - 1) * STEP
        op(`${key}A${i}`, ease(span(t, t0, t0 + 0.3)))
        const dot = $(`${key}A${i}D`)
        const [x, y] = at(a.pts, ease(span(t, t0, t0 + 0.9)))
        dot.setAttribute('cx', x.toFixed(1))
        dot.setAttribute('cy', y.toFixed(1))
        op(dot, t >= t0 && t < t0 + 0.95 ? 1 : 0)
      })
    }
    return { svg, render, dur: +(0.6 + steps * STEP + 2).toFixed(2) }
  }

  // scenes: [{ key, badge, title, text, ...diagram }]
  function run({ scenes, storageKey }) {
    const colors = [...new Set(scenes.flatMap((s) => s.arrows.map((a) => a.color || C.BLUE)))]
    $('stage').querySelector('defs').insertAdjacentHTML('beforeend', colors.map((c) => `<marker id="ah-${c.slice(1)}" viewBox="0 0 10 10" refX="6" refY="5" markerWidth="3.4" markerHeight="3.4" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="${c}"/></marker>`).join(''))
    const R = {}
    const list = scenes.map((S) => {
      const d = diagram(S.key, S)
      $('layers').insertAdjacentHTML('beforeend', d.svg)
      R[S.key] = d.render
      return { key: S.key, title: S.title, text: S.text, badge: S.badge, color: S.color || C.BLUE, dur: d.dur, beats: [] }
    })
    $('msg').classList.add('hidden')
    const fitBadge = (S) => {
      $('badgeText').parentNode.setAttribute('opacity', S.badge ? 1 : 0)
      if (!S.badge) return
      $('badgeText').textContent = S.badge
      const w = $('badgeText').getComputedTextLength() + 56
      $('badgeBg').setAttribute('width', w)
      $('badgeBg').setAttribute('fill', S.color)
      $('badgeText').setAttribute('x', w / 2)
    }
    window.player = FlatPlayer({ mount: $('player'), stage: $('stage'), scenes: list, onEnter: (i, S) => fitBadge(S), render: (t, S) => R[S.key](t), storageKey })
    if (document.fonts && document.fonts.ready) document.fonts.ready.then(() => fitBadge(list[window.player.scene]))
  }

  return { LANG, C, run }
})()
