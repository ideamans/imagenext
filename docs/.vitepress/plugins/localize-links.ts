import path from 'node:path'
import type MarkdownIt from 'markdown-it'
import { copyMap } from '../structure.ts'

/**
 * Keeps a reader in the form section they chose: on a page of a form section, a
 * link to a common page that the section has copied goes to the copy instead
 * (`../guide/install` on /ja/batch/... -> `./install`). Runs after VitePress has
 * rebased the links of included pages and normalized them, so it sees the final
 * href; the dead-link check has already seen the original, which exists.
 */
export function localizeLinks(md: MarkdownIt) {
  const sections = copyMap()
  const inner = md.renderer.rules.link_open!
  md.renderer.rules.link_open = (tokens, idx, options, env, self) => {
    inner(tokens, idx, options, env, self)
    const token = tokens[idx]
    const href = token.attrGet('href')
    const rel: string | undefined = env.relativePath
    if (href && rel && href.startsWith('.')) {
      const pageDir = '/' + path.posix.dirname(rel) + '/'
      const copies = sections.get(pageDir)
      if (copies) {
        const [, target, hash = ''] = href.match(/^([^#?]*)(.*)$/)!
        const abs = path.posix.join(pageDir, target)
        const copy = copies.get(abs)
        if (copy) token.attrSet('href', path.posix.relative(pageDir, copy).replace(/^(?!\.)/, './') + hash)
      }
    }
    return self.renderToken(tokens, idx, options)
  }
}
