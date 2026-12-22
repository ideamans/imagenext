import { withTheme } from 'vitepress-daisyui-theme/config'
import { formSections, nav, sidebar } from './structure.ts'
import { d2Plugin, pruneD2 } from './plugins/d2.ts'
import { localizeLinks } from './plugins/localize-links.ts'

/** Japanese labels of the local search. */
const jaSearch = {
  button: { buttonText: '検索', buttonAriaLabel: '検索' },
  modal: {
    displayDetails: 'ドキュメントを検索',
    resetButtonTitle: '検索をリセット',
    backButtonTitle: '検索を閉じる',
    noResultsText: '見つかりませんでした',
    footer: { selectText: '選択', navigateText: '移動', closeText: '閉じる' },
  },
}

/**
 * English is the canonical language (/en/), Japanese follows (/ja/).
 * The root page is a placeholder until the landing page is designed.
 */
export default withTheme({
  title: 'image/next',
  description: 'Next-generation images for every small site. Six open-source products that serve your images as WebP and AVIF.',
  cleanUrls: true,
  lastUpdated: true,
  // The logo set (decided 2026-12-20) is made outside this repository; public/ holds copies.
  head: [
    ['link', { rel: 'icon', href: '/favicon.ico', sizes: '48x48' }],
    ['link', { rel: 'icon', href: '/favicon.svg', type: 'image/svg+xml' }],
    ['link', { rel: 'apple-touch-icon', href: '/apple-touch-icon.png' }],
    // Analytics (GA4 and Mautic) of www.imagenext.net, served by ideaman's tag manager
    ['script', { src: 'https://tags.ideamans.com/scripts/imagenext.js', async: '' }],
  ],

  // ```d2 blocks become SVG diagrams at build time (see plugins/d2.ts).
  markdown: {
    config(md) {
      md.use(d2Plugin)
      // Last: it needs the hrefs VitePress has rebased and normalized.
      md.use(localizeLinks)
    },
  },
  buildEnd() {
    pruneD2()
  },

  // Every form has "Getting started", "Configuration" and "Operations" pages; add
  // the form's name to <title> so tabs and search results tell them apart.
  transformPageData(pageData) {
    const m = pageData.relativePath.match(/^(en|ja)\/([^/]+)\/(.+)\.md$/)
    if (!m || m[3] === 'index') return
    const form = formSections.find((f) => f.dir === m[2])
    if (form && pageData.title) return { title: `${pageData.title} - ${form.text[m[1] as 'en' | 'ja']}` }
  },

  themeConfig: {
    // The lockup carries the name, so the header shows no title text beside it.
    logo: { light: '/logo.svg', dark: '/logo-dark.svg', alt: 'image/next' },
    siteTitle: false,
    // Colours of the landing page (custom.css)
    daisyui: { light: 'imagenext', dark: 'imagenext-dark' },
    search: {
      provider: 'local',
      options: { locales: { ja: { translations: jaSearch } } },
    },
    socialLinks: [{ icon: 'github', link: 'https://github.com/ideamans/imagenext' }],
    footer: { message: 'Released under the MIT License.', copyright: '© ideamans Inc.' },
  },

  locales: {
    // The root only redirects to a language: an empty label keeps it out of the language menu.
    root: { label: '', lang: 'en' },
    en: {
      label: 'English',
      lang: 'en',
      themeConfig: {
        logoLink: '/en/guide/',
        nav: nav('en'),
        sidebar: sidebar('en'),
        outline: { level: [2, 3], label: 'On this page' },
      },
    },
    ja: {
      label: '日本語',
      lang: 'ja',
      title: 'image/next',
      description: 'すべての小規模サイトを次世代画像に。Web サーバーに合わせた6つの形態で、画像を WebP / AVIF で配信するオープンソースプロジェクトです。',
      themeConfig: {
        logoLink: '/ja/guide/',
        // vitepress-daisyui-theme 0.3.4 reads search.options.translations only, not
        // search.options.locales[lang].translations; repeat them per locale until it does.
        search: { provider: 'local', options: { translations: jaSearch } },
        nav: nav('ja'),
        sidebar: sidebar('ja'),
        outline: { level: [2, 3], label: 'このページの内容' },
        docFooter: { prev: '前のページ', next: '次のページ' },
        lastUpdated: { text: '最終更新' },
        langMenuLabel: '言語',
        returnToTopLabel: 'ページの先頭へ',
        sidebarMenuLabel: 'メニュー',
      },
    },
  },
})
