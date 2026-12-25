import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  base: '/monitor/',
  plugins: [svelte()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    cssCodeSplit: false,
    rollupOptions: {
      output: {
        inlineDynamicImports: true,
        entryFileNames: 'assets/app.js',
        assetFileNames: (info) =>
          info.names?.some((n) => n.endsWith('.css')) ? 'assets/app.css' : 'assets/[name][extname]',
      },
    },
  },
  server: {
    port: 5179,
    proxy: {
      '/monitor/login': 'http://127.0.0.1:8788',
      '/monitor/logout': 'http://127.0.0.1:8788',
      '/api': 'http://127.0.0.1:8788',
      '/metrics': 'http://127.0.0.1:8788',
      '/health': 'http://127.0.0.1:8788',
    },
  },
});
