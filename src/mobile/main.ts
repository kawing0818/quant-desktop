import { createApp } from 'vue';
import '@/assets/styles/variables.css';
import '@/assets/styles/primitives.css';
import './mobile.css';
import { applyServerFromQuery, mobileApi } from './api';
import MobileApp from './MobileApp.vue';

const queryServer = applyServerFromQuery(window.location.search);
if (queryServer) {
  mobileApi.setServerUrl(queryServer);
}

// Mark iOS/PWA standalone mode explicitly so CSS can override WebKit's shortened 100%/100dvh viewport,
// and reset viewport scroll after iOS soft-keyboard dismissal / orientation changes.
const isStandalonePwa =
  (window.navigator as Navigator & { standalone?: boolean }).standalone === true ||
  Boolean(window.matchMedia?.('(display-mode: standalone)').matches) ||
  Boolean(window.matchMedia?.('(display-mode: fullscreen)').matches);
if (isStandalonePwa) {
  document.documentElement.classList.add('is-standalone');
  const resetStandaloneScroll = () => {
    window.scrollTo(0, 0);
  };
  window.addEventListener('focusout', () => {
    setTimeout(resetStandaloneScroll, 60);
  });
  window.addEventListener('orientationchange', () => {
    setTimeout(resetStandaloneScroll, 120);
  });
}

createApp(MobileApp).mount('#app');

if ('serviceWorker' in navigator) {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('./mobile/sw.js').catch(() => {
      // Service worker registration may fail on non-HTTPS dev hosts; ignore gracefully.
    });
  });
}
