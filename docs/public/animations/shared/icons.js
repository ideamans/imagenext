/*
 * アイコンセット。[data-icon] を付けた SVG の <g> の中身を、アイコンセットの画像（/icons/<セット>/<概念>.svg|png）に置き換える。
 * 既定は Streamline Ultimate Color（正式に採用。CC BY 4.0 なので、載せる所に帰属表示が要る）。
 *   ?icons=flat      自前で描いたアイコンのまま（置き換えない）
 *   ?icons=fluent3d  Fluent Emoji 3D（見比べ用）
 *
 *   <g data-icon="server" data-box="0 0 120 120"> …自前の絵… </g>
 *     data-icon: 概念の名前（labs/icon-variants/icons.json のキー）
 *     data-box:  その <g> の座標系で、アイコンを置く範囲 "x y 幅 高さ"
 *
 * render(t) が <g> の中身を書き換える場合は、その <g> には付けない（差し替えた画像が消えるため）。
 * 動的に作る要素にも効くよう、追加された要素も見張る。
 * <html data-icons="streamline"> が付くので、差し替え時だけ隠したい飾りは CSS で [data-icons] の下に書ける。
 */
;(function () {
  const set = new URLSearchParams(location.search).get('icons') || 'streamline'
  if (set !== 'streamline' && set !== 'fluent3d') return
  document.documentElement.dataset.icons = set
  const ext = set === 'fluent3d' ? 'png' : 'svg'
  const base = new URL('../../icons/', document.currentScript.src).href
  const NS = 'http://www.w3.org/2000/svg'

  function swap(g) {
    if (g.dataset.iconSwapped) return
    const [x, y, w, h] = (g.dataset.box || '0 0 100 100').split(/[\s,]+/).map(Number)
    while (g.firstChild) g.removeChild(g.firstChild)
    const im = document.createElementNS(NS, 'image')
    im.setAttribute('href', `${base}${set}/${g.dataset.icon}.${ext}`)
    im.setAttribute('x', x)
    im.setAttribute('y', y)
    im.setAttribute('width', w)
    im.setAttribute('height', h)
    im.setAttribute('preserveAspectRatio', 'xMidYMid meet')
    g.appendChild(im)
    g.dataset.iconSwapped = '1'
  }
  const scan = (root) => {
    if (root.matches && root.matches('[data-icon]')) swap(root)
    root.querySelectorAll && root.querySelectorAll('[data-icon]').forEach(swap)
  }
  const start = () => {
    scan(document)
    new MutationObserver((ms) => ms.forEach((m) => m.addedNodes.forEach((n) => n.nodeType === 1 && scan(n)))).observe(document.body, { childList: true, subtree: true })
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start)
  else start()
})()
