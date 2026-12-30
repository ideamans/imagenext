/**
 * The single source of truth for the documentation tree.
 *
 * The header has one entry for the common documents and one per form:
 *   Common | Batch | PHP | Watch | Apache module | nginx module | Web server  (easiest to install first)
 *   - the common sections (guide, reference, conversion, operations, project)
 *     share one sidebar;
 *   - a form section holds everything that form needs, from overview to
 *     operations, including copies of the common documents it relies on
 *     (`COMMON`, `formCopies`). People who chose a form read only that section.
 *
 * Every page exists in both locales (`docs/en/<dir>/<slug>.md`, `docs/ja/...`);
 * the build fails if a listed page is missing.
 */
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import type { DefaultTheme } from 'vitepress'

type Locale = 'en' | 'ja'
type Text = { en: string; ja: string }
type Page = { slug: string; text: Text }
type Group = { text: Text; pages: Page[] }
type Section = { dir: string; text: Text; groups: Group[]; common?: string[] }

const p = (slug: string, en: string, ja: string): Page => ({ slug, text: { en, ja } })
const g = (en: string, ja: string, pages: Page[]): Group => ({ text: { en, ja }, pages })

// --- common sections -------------------------------------------------------

export const commonSections: Section[] = [
  {
    dir: 'guide',
    text: { en: 'Guide', ja: 'ガイド' },
    groups: [
      g('Introduction', 'はじめに', [
        p('index', 'What is image/next?', 'image/next とは'),
        p('how-it-works', 'How it works', 'しくみ'),
        p('choose-a-form', 'Choosing a form', '導入形態の選び方'),
        p('install', 'Installation', 'インストール'),
      ]),
      g('Serving with your web server', 'Web サーバーの設定で配信する', [
        p('serve-nginx', 'nginx', 'nginx'),
        p('serve-apache', 'Apache (.htaccess)', 'Apache（.htaccess）'),
        p('serve-iis', 'IIS (web.config)', 'IIS（web.config）'),
      ]),
      g('Concepts', '考え方', [
        p('policies', 'Conversion policies', '変換の方針'),
        p('cdn', 'CDNs and Vary', 'CDN と Vary'),
      ]),
    ],
  },
  {
    dir: 'reference',
    text: { en: 'Reference', ja: 'リファレンス' },
    groups: [
      g('Configuration', '設定', [p('configuration', 'Configuration', '設定')]),
      g('Behavior', '動作', [
        p('http', 'HTTP responses', 'HTTP の応答'),
        p('cache-layout', 'Cache layout', 'キャッシュの構成'),
        p('records', 'Records and outcomes', '記録と結果'),
        p('logging', 'Logging', 'ログ'),
      ]),
      g('Commands', 'コマンド', [p('system-changes', 'Commands that change the system', 'システムに変更を加えるコマンド')]),
    ],
  },
  {
    dir: 'conversion',
    text: { en: 'Conversion', ja: '変換' },
    groups: [
      g('Conversion', '変換', [
        p('index', 'Formats and encoders', '形式とエンコーダ'),
        p('variations', 'Input variations', '入力のばらつき'),
        p('color', 'Color and orientation', '色と回転'),
        p('quality', 'Quality and equivalence', '画質と同等性'),
      ]),
    ],
  },
  {
    dir: 'operations',
    text: { en: 'Operations', ja: '運用' },
    groups: [
      g('Operations', '運用', [
        p('index', 'Running in production', '本番での運用'),
        p('upgrades', 'Upgrades and resets', '更新とリセット'),
        p('troubleshooting', 'Troubleshooting', 'トラブルシューティング'),
        p('security-notes', 'Security notes', 'セキュリティに関する注意'),
        p('security', 'Security', 'セキュリティ'),
      ]),
    ],
  },
  {
    dir: 'project',
    text: { en: 'Project', ja: 'プロジェクト' },
    groups: [
      g('Project', 'プロジェクト', [
        p('index', 'Status and roadmap', '状況と予定'),
        p('support', 'Support policy', 'サポート方針'),
        p('license', 'License and CLA', 'ライセンスと CLA'),
        p('contributing', 'Contributing', '貢献の方法'),
      ]),
    ],
  },
]

// --- form sections ---------------------------------------------------------

/**
 * Common documents a form section copies, by key. A form lists the keys it needs
 * (`common`); each becomes a page of the form section at `<form>/<slug>` whose body
 * is the common page itself, pulled in with VitePress's `<!--@include: -->` (see
 * `formCopies` and `docs/<locale>/[form]/[page].md`). The text is written once, in
 * the common page; a reader who chose a form stays in that form's section.
 */
type Common = { link: string; slug: string; group: string; text: Text }
const c = (link: string, slug: string, group: string, en: string, ja: string): Common => ({
  link,
  slug,
  group,
  text: { en, ja },
})
const COMMON: Record<string, Common> = {
  install: c('guide/install', 'install', 'setup', 'Installation', 'インストール'),
  config: c('reference/configuration', 'config-file', 'setup', 'Configuration file', '設定ファイル'),
  nginx: c('guide/serve-nginx', 'serve-nginx', 'serve', 'nginx', 'nginx'),
  apache: c('guide/serve-apache', 'serve-apache', 'serve', 'Apache (.htaccess)', 'Apache（.htaccess）'),
  iis: c('guide/serve-iis', 'serve-iis', 'serve', 'IIS (web.config)', 'IIS（web.config）'),
  policies: c('guide/policies', 'policies', 'concepts', 'Conversion policies', '変換の方針'),
  cdn: c('guide/cdn', 'cdn', 'concepts', 'CDNs and Vary', 'CDN と Vary'),
  variations: c('conversion/variations', 'variations', 'concepts', 'Input variations', '入力のばらつき'),
  batch: c('batch/cli', 'batch-cli', 'reference', 'imagenext-batch commands', 'imagenext-batch のコマンド'),
  http: c('reference/http', 'http', 'reference', 'HTTP responses', 'HTTP の応答'),
  layout: c('reference/cache-layout', 'cache-layout', 'reference', 'Cache layout', 'キャッシュの構成'),
  logging: c('reference/logging', 'logging', 'reference', 'Logging', 'ログ'),
  changes: c('reference/system-changes', 'system-changes', 'reference', 'Commands that change the system', 'システムに変更を加えるコマンド'),
  upgrades: c('operations/upgrades', 'upgrades', 'operations', 'Upgrades and resets', '更新とリセット'),
  troubleshooting: c('operations/troubleshooting', 'troubleshooting', 'operations', 'Troubleshooting', 'トラブルシューティング'),
  securityNotes: c('operations/security-notes', 'security-notes', 'operations', 'Security notes', 'セキュリティに関する注意'),
  security: c('operations/security', 'security', 'operations', 'Security', 'セキュリティ'),
}

/**
 * Sidebar groups of the copied pages, in order. Installation and serving follow
 * the form's introduction group; the others come last. A form group with the
 * same title takes the copies in.
 */
const EARLY_GROUPS = ['setup', 'serve']
const COPY_GROUPS: Record<string, Text> = {
  setup: { en: 'Installation and configuration', ja: 'インストールと設定' },
  serve: { en: 'Serving with your web server', ja: 'Web サーバーの設定で配信する' },
  concepts: { en: 'Concepts', ja: '考え方' },
  reference: { en: 'Reference', ja: 'リファレンス' },
  operations: { en: 'Operations', ja: '運用' },
}

const BASE = ['install', 'config', 'policies', 'cdn', 'layout', 'logging', 'variations', 'upgrades', 'troubleshooting', 'securityNotes', 'security']

export const formSections: Section[] = [
  {
    dir: 'batch',
    text: { en: 'Batch', ja: 'バッチ処理' },
    groups: [
      g('imagenext-batch', 'imagenext-batch', [
        p('index', 'Overview', '概要'),
        p('get-started', 'Getting started', 'はじめかた'),
      ]),
      g('Installation and configuration', 'インストールと設定', [p('install', 'Installation', 'インストール')]),
      g('Running the batch', '一括変換の動かし方', [
        p('schedule', 'cron and deploys', 'cron とデプロイ'),
        p('cgi', 'CGI and web cron (example)', 'CGI と Web cron（作例）'),
        p('offline', 'Converting on another machine', '別のマシンで変換する'),
      ]),
      g('Reference', 'リファレンス', [
        p('cli', 'Commands', 'コマンド'),
        p('operations', 'Operations', '運用'),
      ]),
    ],
    common: ['config', 'nginx', 'apache', 'iis', ...BASE.filter((k) => k !== 'config' && k !== 'install'), 'changes'],
  },
  {
    dir: 'php',
    text: { en: 'PHP', ja: 'PHP' },
    groups: [
      g('imagenext-php', 'imagenext-php', [
        p('index', 'Overview', '概要'),
        p('get-started', 'Getting started', 'はじめかた'),
        p('configuration', 'Configuration', '設定'),
        p('operations', 'Operations', '運用'),
      ]),
    ],
    common: ['install', 'config', 'batch', ...BASE.filter((k) => k !== 'config' && k !== 'install')],
  },
  {
    dir: 'watch',
    text: { en: 'Watch', ja: '監視サービス' },
    groups: [
      g('imagenext-watch', 'imagenext-watch', [
        p('index', 'Overview', '概要'),
        p('get-started', 'Getting started', 'はじめかた'),
      ]),
      g('Reference', 'リファレンス', [
        p('cli', 'Commands', 'コマンド'),
        p('operations', 'Operations', '運用'),
      ]),
    ],
    common: ['install', 'config', 'nginx', 'apache', 'iis', ...BASE.filter((k) => k !== 'config' && k !== 'install'), 'changes'],
  },
  {
    dir: 'apache-module',
    text: { en: 'Apache module', ja: 'Apache モジュール' },
    groups: [
      g('mod_imagenext', 'mod_imagenext', [
        p('index', 'Overview', '概要'),
        p('get-started', 'Getting started', 'はじめかた'),
        p('configuration', 'Configuration', '設定'),
        p('operations', 'Operations', '運用'),
      ]),
    ],
    common: ['install', 'config', 'batch', 'http', ...BASE.filter((k) => k !== 'config' && k !== 'install')],
  },
  {
    dir: 'nginx-module',
    text: { en: 'nginx module', ja: 'nginx モジュール' },
    groups: [
      g('ngx_imagenext', 'ngx_imagenext', [
        p('index', 'Overview', '概要'),
        p('get-started', 'Getting started', 'はじめかた'),
        p('configuration', 'Configuration', '設定'),
        p('operations', 'Operations', '運用'),
      ]),
    ],
    common: ['install', 'config', 'batch', 'http', ...BASE.filter((k) => k !== 'config' && k !== 'install')],
  },
  {
    dir: 'server',
    text: { en: 'Web server', ja: 'Web サーバー' },
    groups: [
      g('imagenext-server', 'imagenext-server', [
        p('index', 'Overview', '概要'),
        p('get-started', 'Getting started', 'はじめかた'),
        p('proxy', 'Proxy mode (CDN and origin)', 'プロキシとして使う（CDN とオリジン）'),
        p('configuration', 'Configuration', '設定'),
        p('operations', 'Operations', '運用'),
      ]),
    ],
    common: ['install', 'config', 'http', ...BASE.filter((k) => k !== 'config' && k !== 'install'), 'changes'],
  },
]

// --- builders ---------------------------------------------------------------

const DOCS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')

function link(locale: Locale, dir: string, slug: string): string {
  return slug === 'index' ? `/${locale}/${dir}/` : `/${locale}/${dir}/${slug}`
}

function check(locale: Locale, dir: string, slug: string) {
  const file = path.join(DOCS, locale, dir, `${slug}.md`)
  if (!fs.existsSync(file)) throw new Error(`structure.ts lists a missing page: ${path.relative(DOCS, file)}`)
}

export function nav(locale: Locale): DefaultTheme.NavItem[] {
  return [
    {
      text: locale === 'en' ? 'Common' : '共通',
      link: `/${locale}/guide/`,
      activeMatch: `^/${locale}/(${commonSections.map((c) => c.dir).join('|')})/`,
    },
    ...formSections.map((f) => ({
      text: f.text[locale],
      link: link(locale, f.dir, 'index'),
      activeMatch: `^/${locale}/${f.dir}/`,
    })),
    // The product site (the landing page) is served at the root of the same host.
    { text: locale === 'en' ? 'Product site' : '製品サイト', link: '/', target: '_self' },
  ]
}

export function sidebar(locale: Locale): DefaultTheme.SidebarMulti {
  const out: DefaultTheme.SidebarMulti = {}
  const groupsOf = (s: Section): DefaultTheme.SidebarItem[] =>
    s.groups.map((grp) => ({
      text: grp.text[locale],
      items: grp.pages.map((pg) => {
        check(locale, s.dir, pg.slug)
        return { text: pg.text[locale], link: link(locale, s.dir, pg.slug) }
      }),
    }))
  // The common documents form one sidebar: one group per section, collapsible.
  const common: DefaultTheme.SidebarItem[] = commonSections.map((s) => ({
    text: s.text[locale],
    collapsed: false,
    items: groupsOf(s).flatMap((grp) => grp.items ?? []),
  }))
  for (const s of commonSections) out[`/${locale}/${s.dir}/`] = common
  for (const f of formSections) {
    const groups = groupsOf(f)
    let early = 1
    for (const [key, title] of Object.entries(COPY_GROUPS)) {
      const items = (f.common ?? [])
        .map((k) => COMMON[k])
        .filter((cm) => cm.group === key)
        .map((cm) => ({ text: cm.text[locale], link: link(locale, f.dir, cm.slug) }))
      if (!items.length) continue
      const same = groups.find((grp) => grp.text === title[locale])
      if (same) same.items = [...(same.items ?? []), ...items]
      else if (EARLY_GROUPS.includes(key)) groups.splice(early++, 0, { text: title[locale], items })
      else groups.push({ text: title[locale], items })
    }
    out[`/${locale}/${f.dir}/`] = groups
  }
  return out
}

// --- copies of the common documents in the form sections -------------------

/**
 * The pages `docs/<locale>/[form]/[page].paths.ts` generates: for every form and
 * every common key it lists, the common page's frontmatter (plus `search: false`,
 * so the local search lists the common page once) and an include of its body.
 * VitePress rebases the relative links of an included page; `localizeLinks`
 * then sends the ones a form has copied to the copy.
 */
export function formCopies(locale: Locale) {
  return formSections.flatMap((f) =>
    (f.common ?? []).map((key) => {
      const cm = COMMON[key]
      const src = path.join(DOCS, locale, `${cm.link}.md`)
      if (!fs.existsSync(src)) throw new Error(`structure.ts copies a missing page: ${path.relative(DOCS, src)}`)
      const fm = fs.readFileSync(src, 'utf8').match(/^---\n([\s\S]*?)\n---\n/)
      const front = `---\n${fm ? fm[1] + '\n' : ''}search: false\n---\n`
      return {
        params: { form: f.dir, page: cm.slug },
        content: `${front}\n<!--@include: @/${locale}/${cm.link}.md-->\n`,
      }
    }),
  )
}

/**
 * For each form section (`/<locale>/<form>/`), the common pages it has copied:
 * `/<locale>/guide/install` -> `/<locale>/<form>/install`.
 */
export function copyMap(): Map<string, Map<string, string>> {
  const out = new Map<string, Map<string, string>>()
  for (const locale of ['en', 'ja'] as Locale[]) {
    for (const f of formSections) {
      const m = new Map<string, string>()
      for (const key of f.common ?? []) m.set(`/${locale}/${COMMON[key].link}`, `/${locale}/${f.dir}/${COMMON[key].slug}`)
      out.set(`/${locale}/${f.dir}/`, m)
    }
  }
  return out
}
