import type { LanguageRegistration } from 'shiki'
import { defineConfig } from 'vitepress'

import '../reference'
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
    nav: [
      { text: 'Guide', link: '/guide/introduction', activeMatch: '^/(guide|configuration|windows|devices|session)/' },
      { text: 'Reference', link: '/reference/settings', activeMatch: '^/reference/' },
      { text: 'Contributing', link: '/contributing/', activeMatch: '^/contributing/' },
    ],
    sidebar: [
      {
        text: 'Getting started',
        items: [
          { text: 'What Transom is', link: '/guide/introduction' },
          { text: 'Install', link: '/guide/install' },
          { text: 'Your first session', link: '/guide/first-session' },
          { text: 'When something goes wrong', link: '/guide/troubleshooting' },
        ],
      },
      {
        text: 'Configuration',
        items: [
          { text: 'The configuration file', link: '/configuration/' },
          { text: 'Keys and buttons', link: '/configuration/binds' },
          { text: 'Rules', link: '/configuration/rules' },
          { text: 'Programs and protocols', link: '/configuration/programs' },
        ],
      },
      {
        text: 'Windows',
        items: [
          { text: 'Layouts', link: '/windows/layouts' },
          { text: 'Floating windows', link: '/windows/floating' },
          { text: 'Workspaces', link: '/windows/workspaces' },
          { text: 'Scratchpads', link: '/windows/scratchpads' },
          { text: 'Focus and attention', link: '/windows/focus' },
        ],
      },
      {
        text: 'Monitors and input',
        items: [
          { text: 'Monitors', link: '/devices/monitors' },
          { text: 'Virtual outputs', link: '/devices/virtual-outputs' },
          { text: 'Keyboard and mouse', link: '/devices/input' },
          { text: 'Input methods', link: '/devices/input-methods' },
        ],
      },
      {
        text: 'The session',
        items: [
          { text: 'Locking and idling', link: '/session/locking' },
          { text: 'Screenshots and recordings', link: '/session/capture' },
          { text: 'Copy, paste and drag', link: '/session/clipboard' },
          { text: 'X11 apps', link: '/session/x11' },
        ],
      },
      {
        text: 'Reference',
        items: [
          { text: 'Settings', link: '/reference/settings' },
          { text: 'Actions', link: '/reference/actions' },
          { text: 'Command line', link: '/reference/command-line' },
          { text: 'Messages', link: '/reference/messages' },
        ],
      },
      { text: 'Contributing', items: [{ text: 'Working on Transom', link: '/contributing/' }] },
    ],
    outline: [2, 3],
    socialLinks: [{ icon: 'github', link: 'https://github.com/QaidVoid/transom' }],
    search: { provider: 'local' },
    footer: { message: 'Licensed under MIT or Apache-2.0, at your option.' },
  },
})
