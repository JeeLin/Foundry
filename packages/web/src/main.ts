import { createApp } from 'vue'
import App from './App.vue'
import { initTheme } from './theme'
import './styles/tokens.css'
import './styles/components.css'
import './styles/home.css'
import './styles/settings.css'

// Resolve the theme before mounting so the first painted frame is already in
// the right palette; applying it inside App would flash the dark defaults.
initTheme(document.documentElement, window.localStorage)

createApp(App).mount('#app')
