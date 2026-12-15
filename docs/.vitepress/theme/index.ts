import DefaultTheme from 'vitepress/theme'
import type { Theme } from 'vitepress'
import HomeTerminal from './components/HomeTerminal.vue'
import './custom.css'

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component('HomeTerminal', HomeTerminal)
  },
} satisfies Theme
