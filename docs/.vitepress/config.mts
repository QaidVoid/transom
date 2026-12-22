import { defineConfig } from 'vitepress'

const description = 'A Wayland compositor and window manager, written in Rust.'

export default defineConfig({
  title: 'Transom',
  description,
  lang: 'en-US',
  cleanUrls: true,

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
        ],
      },
    ],
    search: { provider: 'local' },
    footer: { message: 'Licensed under MIT or Apache-2.0, at your option.' },
  },
})
