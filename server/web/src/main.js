import './app.css';
import './lib/layout.css';
import { initTheme } from './lib/theme.js';
import { reloadForStaleAssets } from './lib/staleAssets.js';
import App from './App.svelte';

// Vite 在动态 import 的 CSS 预加载失败时抛出这个事件；旧页面遇到新部署
// 直接刷新一次，比让用户看到“阅读器加载失败”更符合预期。
window.addEventListener('vite:preloadError', () => {
  reloadForStaleAssets();
});

initTheme();

const app = new App({
  target: document.getElementById('app'),
});

export default app;
