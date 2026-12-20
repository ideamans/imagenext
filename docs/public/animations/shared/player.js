/*
 * 2Dフラット シリーズ共通のプレイヤー。
 * シーンの進行・説明モード（区切りで自動停止）・前へ/次へ・シークバー・速度・キー操作を受け持つ。
 * 各ページは scenes と onEnter / render だけを書けばよい。描画は t（シーン内の秒）だけから決まるように書くこと
 * （シークや「前へ」で任意の t に飛ぶため、フレーム間で状態を持ち越さない）。
 *
 *   FlatPlayer({
 *     mount: document.getElementById('player'),   // キャプション・バー・ボタンをここに組み立てる
 *     stage: document.getElementById('stage'),     // data-scene と [data-show] の切り替え対象
 *     scenes: [{ key, title, text, dur, color, beats: [[秒, '区切りの名前'], ...] }],
 *     onEnter(i, scene) {},                        // シーンに入ったとき（任意）
 *     render(t, scene, i) {},                      // 毎フレーム
 *     storageKey: 'psq-flat-01',                   // 説明モードの記憶に使う（任意）
 *   })
 *
 * [data-show="rec play"] を付けた要素は、そのシーンでだけ表示される。
 * URL に ?step=1 を付けると説明モードで開く。?scene=2 で3つ目のシーンから始める。?autoplay=0 で止めた状態で開く。
 *
 * 読み上げ付きの動画があれば「動画で見る」のボタンを出し、押すとポップアップで再生する（V キーでも開く）。
 * 動画の有無はページから見て ../../animation-videos/index.json の一覧で決める（scripts/lib/animation-videos.mjs）。
 * 一覧が取れなければボタンは出ない。開いているあいだはアニメーションを止め、閉じると元の状態に戻す。
 *
 * ?embed=1 は他のサイトへの埋め込み（instructions.ideamans.com の embed.js）用の表示で、アイコンの帰属表示を足す。
 * iframe の中で開いたときは、親のページと postMessage でやりとりする（埋め込みでなくても送る。受け手がいなければ何も起きない）。
 *   送る:   { source: 'ideamans-animation', type, ... }
 *           ready（scenes）・resize（height）・scene（scene）・state（playing・stepMode）・stop（label）・time（scene・t。再生中に 0.25 秒ごと）
 *   受ける: { target: 'ideamans-animation', cmd } — play・pause・next・prev・seek（t）・scene（scene）・step（on）
 */
;(function () {
  const EPS = 0.02
  const SPEEDS = [1, 0.5, 0.75]

  function FlatPlayer(opt) {
    const { scenes, mount, stage } = opt
    const onEnter = opt.onEnter || (() => {})
    const draw = opt.render || (() => {})
    const storageKey = opt.storageKey ? `${opt.storageKey}-step` : null

    mount.innerHTML = `
      <div class="caption" aria-live="polite"></div>
      <div class="bar" title="クリック・ドラッグで移動"><i></i></div>
      <div class="controls">
        ${scenes.map((s, i) => `<button data-s="${i}">${s.title}</button>`).join('')}
        <div class="right">
          <span class="stop-note"></span>
          <button data-a="video" hidden title="読み上げ付きの動画をポップアップで再生（V キー）">▶ 動画で見る</button>
          <button class="toggle" data-a="step" title="説明の区切りごとに自動で止める（S キー）">説明モード</button>
          <button data-a="speed" title="再生速度">1×</button>
          <button class="icon" data-a="prev" title="前へ（← キー）">⏮</button>
          <button data-a="pp">❚❚ 一時停止</button>
          <button class="icon" data-a="next" title="次へ（→ キー）">⏭</button>
        </div>
      </div>`
    const q = (s) => mount.querySelector(s)
    const caption = q('.caption')
    const bar = q('.bar')
    const barFill = q('.bar i')
    const note = q('.stop-note')
    const btn = (a) => q(`[data-a="${a}"]`)

    let scene = 0
    let t = 0
    let playing = true
    let stepMode = false
    let speed = 1
    let stopLabel = ''
    let pausedAt = null // 説明モードで止まっている区切り（再開時にこれだけ飛ばす）
    let last = null
    let lastTime = 0

    const embedded = window.parent !== window
    const post = (type, data) => {
      if (embedded) window.parent.postMessage({ source: 'ideamans-animation', type, ...data }, '*')
    }

    const stops = (i) => [...(scenes[i].beats || []).map((b) => b[0]), scenes[i].dur]
    const labelAt = (i, v) => {
      const b = (scenes[i].beats || []).find((b) => Math.abs(b[0] - v) < EPS)
      return b ? b[1] : `${scenes[i].title} おわり`
    }

    function setStop(label) {
      stopLabel = label
      note.textContent = label ? `⏸ ${label}` : ''
      note.classList.toggle('on', !!label)
      if (label) post('stop', { scene, t, label })
    }

    function enterScene(i) {
      scene = i
      t = 0
      pausedAt = null
      const S = scenes[i]
      if (stage) {
        stage.dataset.scene = S.key
        stage.querySelectorAll('[data-show]').forEach((el) => {
          el.classList.add('fade')
          el.classList.toggle('hidden', !el.dataset.show.split(' ').includes(S.key))
        })
      }
      document.documentElement.style.setProperty('--scene-color', S.color || 'var(--ink)')
      caption.innerHTML = `<b>${S.title}</b>${S.text}`
      mount.querySelectorAll('[data-s]').forEach((b) => b.classList.toggle('on', +b.dataset.s === i))
      bar.querySelectorAll('b').forEach((b) => b.remove())
      ;(S.beats || []).forEach(([v]) => {
        const tick = document.createElement('b')
        tick.style.left = `${(v / S.dur) * 100}%`
        bar.appendChild(tick)
      })
      setStop('')
      onEnter(i, S)
      render()
      post('scene', { scene: i })
    }

    function render() {
      const S = scenes[scene]
      barFill.style.width = `${(t / S.dur) * 100}%`
      draw(t, S, scene)
    }

    function frame(ts) {
      if (last === null) last = ts
      const dt = Math.min(0.1, (ts - last) / 1000)
      last = ts
      if (playing) {
        const nt = t + dt * speed
        if (stepMode) {
          // 止まっていた区切りそのものだけを除外する。t は dt の積算で 8.99999… のように
          // 区切りの直前に来ることがあるので、時刻の幅で除外すると次の区切りを取りこぼす
          const stop = stops(scene).find((v) => v !== pausedAt && v >= t - 1e-9)
          if (stop !== undefined && nt >= stop) {
            t = stop
            pausedAt = stop
            setStop(labelAt(scene, stop))
            setPlaying(false)
          } else {
            t = nt
          }
        } else {
          t = nt
          if (t >= scenes[scene].dur) enterScene((scene + 1) % scenes.length)
        }
        if (Math.abs(t - lastTime) >= 0.25) {
          lastTime = t
          post('time', { scene, t })
        }
      }
      render()
      requestAnimationFrame(frame)
    }

    function setPlaying(v) {
      // シーン末尾で止まっているときは、次のシーンの頭から再開する
      if (v && t >= scenes[scene].dur - EPS) enterScene((scene + 1) % scenes.length)
      if (v) setStop('')
      playing = v
      btn('pp').textContent = v ? '❚❚ 一時停止' : stepMode && stopLabel ? '▶ 続ける' : '▶ 再生'
      post('state', { playing, stepMode })
    }

    function seek(v) {
      t = Math.max(0, Math.min(scenes[scene].dur, v))
      pausedAt = null
      lastTime = t
      setStop('')
      render()
      post('time', { scene, t })
    }

    // 次へ: 説明モードでは次の区切りまで再生、通常は次のシーンへ
    function next() {
      if (stepMode) setPlaying(true)
      else enterScene((scene + 1) % scenes.length)
    }

    // 前へ: 説明モードでは1つ前の区切りへ、通常はシーンの頭（頭なら前のシーン）へ
    function prev() {
      const marks = stepMode ? [0, ...stops(scene)] : [0]
      const before = marks.filter((v) => v < t - 0.3)
      if (before.length) {
        seek(Math.max(...before))
      } else {
        const p = (scene + scenes.length - 1) % scenes.length
        enterScene(p)
        if (stepMode) {
          const s = stops(p)
          seek(s.length > 1 ? s[s.length - 2] : 0)
        }
      }
      if (stepMode && t > 0) {
        pausedAt = t
        setStop(labelAt(scene, t))
      }
      setPlaying(false)
    }

    function setStepMode(v) {
      stepMode = v
      btn('step').classList.toggle('on', v)
      bar.classList.toggle('step', v)
      if (!v) setStop('')
      setPlaying(playing)
      if (storageKey) try { localStorage.setItem(storageKey, v ? '1' : '0') } catch (e) {}
    }

    function cycleSpeed() {
      speed = SPEEDS[(SPEEDS.indexOf(speed) + 1) % SPEEDS.length]
      btn('speed').textContent = `${speed}×`
    }

    mount.querySelectorAll('[data-s]').forEach((b) => b.addEventListener('click', () => enterScene(+b.dataset.s)))
    btn('pp').addEventListener('click', () => setPlaying(!playing))
    btn('next').addEventListener('click', next)
    btn('prev').addEventListener('click', prev)
    btn('step').addEventListener('click', () => setStepMode(!stepMode))
    btn('speed').addEventListener('click', cycleSpeed)

    // 進捗バーのクリック・ドラッグでシーン内を移動（ドラッグ中は止める）
    let dragging = false
    let wasPlaying = false
    const seekFromEvent = (e) => {
      const r = bar.getBoundingClientRect()
      seek(((e.clientX - r.left) / r.width) * scenes[scene].dur)
    }
    bar.addEventListener('pointerdown', (e) => {
      dragging = true
      wasPlaying = playing
      playing = false
      bar.setPointerCapture(e.pointerId)
      seekFromEvent(e)
    })
    bar.addEventListener('pointermove', (e) => { if (dragging) seekFromEvent(e) })
    const endDrag = () => {
      if (!dragging) return
      dragging = false
      setPlaying(wasPlaying)
    }
    bar.addEventListener('pointerup', endDrag)
    bar.addEventListener('pointercancel', endDrag)

    document.addEventListener('keydown', (e) => {
      if (videoBox) return // 動画を開いているあいだのキーは動画のもの
      if (e.target.closest && e.target.closest('button') && (e.key === ' ' || e.key === 'Enter')) return
      if (e.key === ' ') { e.preventDefault(); setPlaying(!playing) }
      else if (e.key === 'ArrowRight') { e.preventDefault(); next() }
      else if (e.key === 'ArrowLeft') { e.preventDefault(); prev() }
      else if (e.key === 's' || e.key === 'S') setStepMode(!stepMode)
      else if ((e.key === 'v' || e.key === 'V') && !btn('video').hidden) openVideo()
      else if (/^[1-9]$/.test(e.key) && +e.key <= scenes.length) enterScene(+e.key - 1)
    })

    // 読み上げ付きの動画（/animation-videos/<製品>/<作品>.mp4）をポップアップで再生する
    const videoBase = new URL('../../animation-videos/', location.href)
    const workId = location.pathname.replace(/\.html$/, '').split('/').slice(-2).join('/')
    let videoBox = null
    let resumeAfterVideo = false
    function openVideo() {
      if (videoBox) return
      resumeAfterVideo = playing
      setPlaying(false)
      videoBox = document.createElement('div')
      videoBox.className = 'video-popup'
      videoBox.innerHTML = `
        <div class="video-popup-inner" role="dialog" aria-modal="true" aria-label="読み上げ付きの動画">
          <button class="video-popup-close" title="閉じる（Esc キー）" aria-label="閉じる">×</button>
          <video controls playsinline preload="auto" src="${videoBase}${workId}.mp4">
            <track kind="subtitles" srclang="ja" label="日本語" src="${videoBase}${workId}.vtt">
          </video>
        </div>`
      const video = videoBox.querySelector('video')
      videoBox.addEventListener('click', (e) => { if (e.target === videoBox) closeVideo() })
      videoBox.querySelector('.video-popup-close').addEventListener('click', closeVideo)
      document.body.appendChild(videoBox)
      // ボタンを押した操作の続きなので、音ありで自動再生できる
      video.play().catch(() => {})
      video.focus({ preventScroll: true })
      video.scrollIntoView({ block: 'center' }) // 埋め込み先で動画が画面の真ん中に来るよう送る（上端に合わせると固定のヘッダーに隠れる）
    }
    function closeVideo() {
      if (!videoBox) return
      videoBox.querySelector('video').pause()
      videoBox.remove()
      videoBox = null
      if (resumeAfterVideo) setPlaying(true)
      btn('video').focus({ preventScroll: true })
    }
    btn('video').addEventListener('click', openVideo)
    document.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeVideo() }, true)
    fetch(new URL('index.json', videoBase))
      .then((r) => (r.ok ? r.json() : []))
      .then((list) => { btn('video').hidden = !(Array.isArray(list) && list.includes(workId)) })
      .catch(() => {})

    const params = new URLSearchParams(location.search)
    const sceneIndex = (v) => Math.max(0, Math.min(scenes.length - 1, Math.trunc(+v || 0)))
    if (params.get('embed') === '1') {
      document.documentElement.dataset.embed = '1'
      const credit = document.createElement('div')
      credit.className = 'embed-credit'
      credit.innerHTML = 'Icons by <a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a>（CC BY 4.0）'
        + ' ／ <a href="https://www.ideamans.com/" target="_blank" rel="noopener">アイデアマンズ</a>'
      mount.appendChild(credit)
    }
    enterScene(sceneIndex(params.get('scene')))
    let initStep = params.get('step') === '1'
    if (storageKey) try { if (localStorage.getItem(storageKey) === '1') initStep = true } catch (e) {}
    if (initStep) setStepMode(true)
    if (params.get('autoplay') === '0') setPlaying(false)
    requestAnimationFrame(frame)

    // 親のページ（embed.js）からの操作
    window.addEventListener('message', (e) => {
      const m = e.data
      if (e.source !== window.parent || !m || m.target !== 'ideamans-animation') return
      if (m.cmd === 'play') setPlaying(true)
      else if (m.cmd === 'pause') setPlaying(false)
      else if (m.cmd === 'next') next()
      else if (m.cmd === 'prev') prev()
      else if (m.cmd === 'seek') seek(+m.t || 0)
      else if (m.cmd === 'scene') enterScene(sceneIndex(m.scene))
      else if (m.cmd === 'step') setStepMode(!!m.on)
    })
    if (embedded) {
      // 幅で説明文や操作ボタンの折り返しが変わるので、body の大きさが変わるたびに高さを知らせる
      const report = () => post('resize', { height: Math.ceil(document.body.getBoundingClientRect().height) })
      new ResizeObserver(report).observe(document.body)
      post('ready', {
        title: document.title,
        scenes: scenes.map((s) => ({ key: s.key, title: s.title, dur: s.dur, beats: s.beats || [] })),
        scene,
        playing,
        stepMode,
      })
      report()
    }

    return { scenes, enterScene, seek, setPlaying, setStepMode, next, prev, get t() { return t }, get scene() { return scene } }
  }

  FlatPlayer.ease = (u) => (u < 0.5 ? 2 * u * u : 1 - Math.pow(-2 * u + 2, 2) / 2)
  FlatPlayer.clamp = (v, a, b) => Math.max(a, Math.min(b, v))
  // 0〜1 の区間に正規化する。t が a より前なら 0、b より後なら 1
  FlatPlayer.span = (t, a, b) => FlatPlayer.clamp((t - a) / (b - a), 0, 1)

  window.FlatPlayer = FlatPlayer
})()
