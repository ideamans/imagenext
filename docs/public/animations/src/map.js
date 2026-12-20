// 各形態の構成図：どのコンポーネントの間をどのデータが流れるか。<html data-work> で形態を選ぶ。
// 出典: docs/<lang>/<形態>/index.md（詳しい流れ）と CLAUDE.md の「Documentation site」。数字は載せない。
// WebP 版をドキュメントルートに置くのはバッチ処理と PHP だけ。Web サーバーとモジュールは別の場所（/var/lib/imagenext）なので「ディスク」と書く。
(() => {
  const { LANG, C, run } = INX
  const work = document.documentElement.dataset.work
  const ja = LANG === 'ja'
  const T = (j, e) => (ja ? j : e)

  // よく使う部品（座標は 1600×900 の舞台）
  const browser = { x: 40, y: 170, w: 300, h: 250, ic: 'browser', label: T('ブラウザ', 'Browser') }
  const ROWS = [['jpeg', T('オリジナル', 'Originals')], ['webp', T('WebP 版', 'WebP versions')]]
  const docroot = (rows = ROWS) => ({ x: 1180, y: 150, w: 380, h: 290, title: T('ドキュメントルート', 'Document root'), rows })
  const REQ = { step: 1, pts: [[340, 250], [560, 250]], label: T('① リクエスト', '① Request'), at: [450, 210] }
  const answer = (step, from = 560) => ({ step, pts: [[from, 350], [340, 350]], label: T(`${'①②③④⑤⑥'[step - 1]} WebP 版\nか JPEG 版`, `${'①②③④⑤⑥'[step - 1]} WebP\nor JPEG`), at: [450, 405] })

  const WORKS = {
    watch: [{
      key: 'watch', title: T('監視サービスの構成', 'How the watch form fits together'),
      text: T('Web サーバーは、ブラウザに合わせて WebP 版か JPEG 版を返す標準の機能だけで配信します。常駐する imagenext-watch がドキュメントルートの変更の通知を受け、変わった画像をすぐに変換します。棚卸しも内部で計画するので、cron は要りません。',
        'The web server delivers with its built-in negotiation alone: the WebP version or the JPEG, as the browser accepts. imagenext-watch runs as a service, is notified of changes in the document root and converts changed images at once. It also schedules its own inventories, so no cron is needed.'),
      boxes: [
        browser,
        { x: 560, y: 170, w: 380, h: 250, ic: 'server', label: 'Apache・nginx', sub: T('標準の返し分け', 'built-in negotiation') },
        { x: 560, y: 600, w: 380, h: 230, ic: 'search', label: 'imagenext-watch', sub: T('常駐・監視', 'service, watching'), ours: true },
      ],
      stores: [docroot([['jpeg', T('オリジナル', 'Originals')], ['webp', T('WebP 版のツリー', 'WebP tree')]])],
      arrows: [
        REQ,
        { step: 2, pts: [[1180, 295], [940, 295]], label: T('② WebP 版が\nあれば読む', '② reads WebP\nif present'), at: [1060, 350] },
        answer(3),
        { step: 4, pts: [[1260, 440], [1260, 660], [940, 660]], color: C.MUTED, label: T('④ 変更を通知', '④ change notice'), at: [1100, 615] },
        { step: 5, pts: [[940, 770], [1440, 770], [1440, 440]], color: C.GREEN, label: T('⑤ すぐに\nWebP 版を書く', '⑤ writes WebP\nat once'), at: [1190, 830] },
        { step: 6, pts: [[750, 600], [750, 420]], color: C.PURPLE, dashed: true, label: T('⑥ 設定を出力', '⑥ writes config'), at: [900, 510] },
      ],
    }],

    batch: [{
      key: 'batch', title: T('バッチ処理の構成', 'How the batch form fits together'),
      text: T('Web サーバーは、ブラウザに合わせて WebP 版か JPEG 版を返す標準の機能だけで配信します。WebP 版のツリーは、cron などで定期的に起動した imagenext-batch が作って最新に保ちます。Web サーバーの設定も imagenext-batch が出力します。',
        'The web server delivers with its built-in negotiation alone: the WebP version or the JPEG, as the browser accepts. imagenext-batch, started on a schedule by cron or similar, builds the WebP tree and keeps it current. It also writes the web server configuration.'),
      boxes: [
        browser,
        { x: 560, y: 170, w: 380, h: 250, ic: 'server', label: 'Apache・nginx', sub: T('標準の返し分け', 'built-in negotiation') },
        { x: 40, y: 600, w: 300, h: 230, ic: 'clock', label: T('cron など', 'cron, etc.'), sub: T('定期的に起動', 'on a schedule') },
        { x: 560, y: 600, w: 380, h: 230, ic: 'cli', label: 'imagenext-batch', sub: T('一括変換', 'bulk conversion'), ours: true },
      ],
      stores: [docroot([['jpeg', T('オリジナル', 'Originals')], ['webp', T('WebP 版のツリー', 'WebP tree')]])],
      arrows: [
        REQ,
        { step: 2, pts: [[1180, 295], [940, 295]], label: T('② WebP 版が\nあれば読む', '② reads WebP\nif present'), at: [1060, 350] },
        answer(3),
        { step: 4, pts: [[340, 715], [560, 715]], color: C.MUTED, label: T('④ 起動', '④ start'), at: [450, 675] },
        { step: 5, pts: [[940, 715], [1370, 715], [1370, 440]], color: C.GREEN, label: T('⑤ JPEG を読み\nWebP 版を書く', '⑤ reads JPEG\nwrites WebP'), at: [1155, 780] },
        { step: 6, pts: [[750, 600], [750, 420]], color: C.PURPLE, dashed: true, label: T('⑥ 設定を出力', '⑥ writes config'), at: [880, 510] },
      ],
    }],

    server: [{
      key: 'local', badge: T('ローカルのモード', 'Local mode'), title: T('ローカルのモード', 'Local mode'),
      text: T('Web サーバーは画像のリクエストだけを imagenext-server に転送します。imagenext-server はオリジナルと WebP 版を照合して、WebP 版か JPEG 版を返します。WebP 版がなければ、応答のあとで内蔵のワーカーが変換します。',
        'The web server forwards only image requests to imagenext-server. imagenext-server compares the original with its WebP version and returns the WebP or the JPEG. If there is no WebP version yet, its built-in workers convert the image after the response.'),
      boxes: [
        browser,
        { x: 560, y: 170, w: 340, h: 250, ic: 'server', label: 'Apache・nginx', sub: T('TLS・HTTP/2', 'TLS, HTTP/2') },
        { x: 1180, y: 170, w: 380, h: 250, ic: 'engine', label: 'imagenext-server', sub: T('常駐・ワーカー内蔵', 'daemon with workers'), ours: true },
      ],
      stores: [{ x: 1180, y: 580, w: 380, h: 270, title: T('ディスク', 'Disk'), rows: ROWS }],
      arrows: [
        REQ,
        { step: 2, pts: [[900, 250], [1180, 250]], label: T('② 画像だけ転送', '② images only'), at: [1040, 210] },
        { step: 3, pts: [[1260, 580], [1260, 420]], label: T('③ 照合して読む', '③ compare, read'), at: [1100, 500] },
        { step: 4, pts: [[1180, 350], [900, 350]], label: T('④ WebP 版\nか JPEG 版', '④ WebP\nor JPEG'), at: [1040, 405] },
        { step: 4, pts: [[560, 350], [340, 350]] },
        { step: 5, pts: [[1470, 420], [1470, 580]], color: C.GREEN, label: T('⑤ あとで変換', '⑤ convert later'), at: [1365, 500] },
      ],
    }, {
      key: 'proxy', badge: T('プロキシのモード', 'Proxy mode'), color: C.PURPLE, title: T('プロキシのモード', 'Proxy mode'),
      text: T('CDN とオリジンの間に置きます。CDN のキャッシュにない画像のリクエストが imagenext-server に届き、imagenext-server はオリジンからオリジナルを取得して手元に写し、WebP 版を作ります。オリジンは変更しません。',
        'It sits between the CDN and the origin. Requests for images the CDN has not cached reach imagenext-server, which fetches the original from the origin, keeps a copy and makes the WebP version. The origin is not changed.'),
      boxes: [
        browser,
        { x: 560, y: 170, w: 340, h: 250, ic: 'cdn', label: 'CDN', sub: T('Accept で分けて\nキャッシュ', 'caches per\nAccept') },
        { x: 1180, y: 170, w: 380, h: 250, ic: 'engine', label: 'imagenext-server', sub: T('プロキシのモード', 'proxy mode'), ours: true },
        { x: 1300, y: 600, w: 260, h: 230, ic: 'server', label: T('オリジン', 'Origin'), sub: T('変更しない', 'unchanged') },
      ],
      stores: [{ x: 560, y: 580, w: 440, h: 270, title: T('手元のキャッシュ', 'Local cache'), rows: [['jpeg', T('取得したオリジナル', 'Fetched originals')], ['webp', T('WebP 版', 'WebP versions')]] }],
      arrows: [
        REQ,
        { step: 2, pts: [[900, 250], [1180, 250]], label: T('② キャッシュにない', '② not cached'), at: [1040, 210] },
        { step: 3, pts: [[1430, 420], [1430, 600]], label: T('③ 取得・確認', '③ fetch, check'), at: [1315, 540] },
        { step: 4, pts: [[1240, 420], [1240, 500], [780, 500], [780, 580]], color: C.GREEN, label: T('④ 写して変換', '④ copy, convert'), at: [1010, 500] },
        { step: 5, pts: [[1180, 350], [900, 350]], label: T('⑤ WebP 版\nか JPEG 版', '⑤ WebP\nor JPEG'), at: [1040, 405] },
        { step: 5, pts: [[560, 350], [340, 350]] },
      ],
    }],

    php: [{
      key: 'php', title: T('PHP の構成', 'How the PHP form fits together'),
      text: T('Apache は .htaccess の規則で、画像のリクエストをすべて imagenext.php に渡します。imagenext.php はオリジナルと WebP 版の更新時刻を比べ、新しい WebP 版があればそれを、なければ JPEG 版を返し、そのあとで同梱の imagenext-batch を起動して WebP 版を作ります。どちらもアップロードするフォルダに入っています。',
        'Through the .htaccess rules, Apache hands every image request to imagenext.php. It compares the modification times of the original and its WebP version, returns the WebP version when it is current, otherwise the JPEG, and then starts the bundled imagenext-batch to make the WebP version. Both come in the folder you upload.'),
      groups: [{ x: 530, y: 575, w: 1050, h: 290, label: T('アップロードするフォルダ', 'The uploaded folder') }],
      boxes: [
        browser,
        { x: 560, y: 170, w: 380, h: 250, ic: 'server', label: 'Apache', sub: T('.htaccess の規則', '.htaccess rules') },
        { x: 560, y: 610, w: 380, h: 230, ic: 'plugin', label: 'imagenext.php', sub: T('時刻を比べて返す', 'compares, returns'), ours: true },
        { x: 1180, y: 610, w: 380, h: 230, ic: 'cli', label: 'imagenext-batch', sub: T('同梱の変換プログラム', 'bundled converter'), ours: true },
      ],
      stores: [docroot()],
      arrows: [
        REQ,
        { step: 2, pts: [[750, 420], [750, 610]], label: T('② 画像は\nすべて PHP へ', '② every image\nto PHP'), at: [750, 500] },
        { step: 3, pts: [[1180, 400], [1060, 400], [1060, 650], [940, 650]], label: T('③ 時刻を比べ\nどちらかを読む', '③ compares times,\nreads one'), at: [1060, 495] },
        answer(4),
        { step: 5, pts: [[940, 770], [1180, 770]], color: C.GREEN, label: T('⑤ あとで起動', '⑤ start later'), at: [1060, 725] },
        { step: 6, pts: [[1370, 610], [1370, 440]], color: C.GREEN, label: T('⑥ JPEG を読み\nWebP 版を書く', '⑥ reads JPEG\nwrites WebP'), at: [1470, 495] },
      ],
    }],
  }

  // Apache・nginx のモジュールは同じ形
  const module = (server, mod) => [{
    key: 'module', title: T(`${server} モジュールの構成`, `How the ${server} module fits together`),
    text: T(`${server} に足した ${mod} が、リクエストのたびにオリジナルと WebP 版を照合し、WebP 版か JPEG 版を ${server} 自身が返します。WebP 版がなければ、応答のあとで同梱の imagenext-convert を起動して作ります。`,
      `${mod}, added to ${server}, compares the original with its WebP version on every request, and ${server} itself returns the WebP or the JPEG. If there is no WebP version yet, it starts the bundled imagenext-convert after the response.`),
    boxes: [
      browser,
      { x: 560, y: 170, w: 380, h: 250, ic: 'server', label: server, sub: `＋ ${mod}`, ours: true },
      { x: 560, y: 610, w: 380, h: 230, ic: 'cli', label: 'imagenext-convert', sub: T('同梱の変換プログラム', 'bundled converter'), ours: true },
    ],
    stores: [{ ...docroot(), title: T('ディスク', 'Disk') }],
    arrows: [
      REQ,
      { step: 2, pts: [[1180, 295], [940, 295]], label: T('② 照合して\n読む', '② compare,\nread'), at: [1060, 350] },
      answer(3),
      { step: 4, pts: [[750, 420], [750, 610]], color: C.GREEN, label: T('④ なければ\nあとで起動', '④ if none,\nstart later'), at: [870, 515] },
      { step: 5, pts: [[940, 725], [1370, 725], [1370, 440]], color: C.GREEN, label: T('⑤ JPEG を読み\nWebP 版を書く', '⑤ reads JPEG\nwrites WebP'), at: [1155, 790] },
    ],
  }]
  WORKS['apache-module'] = module('Apache', 'mod_imagenext')
  WORKS['nginx-module'] = module('nginx', 'ngx_imagenext')

  run({ scenes: WORKS[work], storageKey: `inx-map-${work}-${LANG}` })
})()
