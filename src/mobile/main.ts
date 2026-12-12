import { createApp } from 'vue';
import '@/assets/styles/variables.css';
import './mobile.css';
import { applyServerFromQuery, mobileApi } from './api';
import MobileApp from './MobileApp.vue';

const queryServer = applyServerFromQuery(window.location.search);
if (queryServer) {
  mobileApi.setServerUrl(queryServer);
}

createApp(MobileApp).mount('#app');

if ('serviceWorker' in navigator) {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('./mobile/sw.js').catch(() => {
      // Service worker registration may fail on non-HTTPS dev hosts; ignore gracefully.
    });
  });
}
