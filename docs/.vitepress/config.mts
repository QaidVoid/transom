import type { LanguageRegistration } from 'shiki'
import { defineConfig } from 'vitepress'

import grammar from './stav.tmLanguage.json'

const stav = { ...grammar, name: 'stav' } as unknown as LanguageRegistration

const description =
  "Your desktop as stained glass: a Wayland compositor with a different layout for every workspace, and a typed config that's checked before it touches your session."

export default defineConfig({
  title: 'Transom',
  description,
  lang: 'en-US',
  cleanUrls: true,
  markdown: { languages: [stav] },

  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: '/favicon.svg' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:title', content: 'Transom' }],
    ['meta', { property: 'og:description', content: description }],
  ],

  themeConfig: {
    logo: '/favicon.svg',
    nav: [{ text: 'Guide', link: '/guide/introduction', activeMatch: '/guide/' }],
    sidebar: [
      {
        text: 'Guide',
        items: [
          { text: 'Introduction', link: '/guide/introduction' },
          { text: 'Building from source', link: '/guide/building' },
          { text: 'Asking from other programs', link: '/guide/programs' },
        ],
      },
    ],
    search: { provider: 'local' },
    footer: { message: 'Licensed under MIT or Apache-2.0, at your option.' },
  },
})
