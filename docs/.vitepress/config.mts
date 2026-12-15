import { defineConfig } from 'vitepress'

const repo = 'https://github.com/pomaretta/devctl'

// Served as a GitHub project page: https://pomaretta.github.io/devctl/
// Set DOCS_BASE=/ to serve it from a custom domain or the site root.
const base = process.env.DOCS_BASE ?? '/devctl/'

export default defineConfig({
  base,
  lang: 'en-US',
  title: 'devctl',
  titleTemplate: ':title · devctl',
  description:
    'Every local service has an owner. Isolate, share and trace the dev services, containers and processes on your Mac, per project, worktree and folder.',
  cleanUrls: true,
  lastUpdated: true,
  appearance: 'dark',
  srcExclude: ['README.md'],

  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}mark.svg` }],
    ['meta', { name: 'theme-color', content: '#3ddc84' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:title', content: 'devctl: every local service has an owner' }],
    [
      'meta',
      {
        property: 'og:description',
        content:
          'Isolate, share and trace the dev services, containers and processes on your Mac, whether you started them or a coding agent did.',
      },
    ],
  ],

  themeConfig: {
    logo: '/mark.svg',
    siteTitle: 'devctl',

    nav: [
      { text: 'Guide', link: '/install', activeMatch: '^/(install|concepts|configuration|agents|commands)' },
      { text: 'Changelog', link: `${repo}/blob/main/CHANGELOG.md` },
      {
        text: 'v0.1.0',
        items: [
          { text: 'Releases', link: `${repo}/releases` },
          { text: 'Changelog', link: `${repo}/blob/main/CHANGELOG.md` },
        ],
      },
    ],

    sidebar: [
      {
        text: 'Getting started',
        items: [
          { text: 'Install', link: '/install' },
          { text: 'Quick start', link: '/install#quick-start' },
        ],
      },
      {
        text: 'Guide',
        items: [
          { text: 'Concepts', link: '/concepts' },
          { text: 'Configuration', link: '/configuration' },
          { text: 'Coding agents', link: '/agents' },
          { text: 'Commands', link: '/commands' },
        ],
      },
    ],

    socialLinks: [{ icon: 'github', link: repo }],

    editLink: {
      pattern: `${repo}/edit/main/docs/:path`,
      text: 'Edit this page on GitHub',
    },

    search: { provider: 'local' },

    outline: { level: [2, 3] },

    footer: {
      message: 'Released under the MIT License.',
      copyright: 'Copyright © 2026 Carlos Pomares',
    },
  },
})
