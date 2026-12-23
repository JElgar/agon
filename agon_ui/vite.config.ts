import { defineConfig, loadEnv, type Rollup } from 'vite'
import react from '@vitejs/plugin-react'
import { VitePWA } from 'vite-plugin-pwa'
import path from 'path'
import tailwindcss from "@tailwindcss/vite"

/** Whether `id` is reachable from an entry module through static imports
 *  alone, i.e. it's loaded at startup. Results are memoized per build. */
const staticReach = new Map<string, boolean>()
function staticallyImportedByEntry(
  id: string,
  getModuleInfo: Rollup.GetModuleInfo,
  stack: string[] = [],
): boolean {
  const cached = staticReach.get(id)
  if (cached !== undefined) return cached
  // A cycle back to a module already on the stack adds no new path.
  if (stack.includes(id)) return false
  const info = getModuleInfo(id)
  const result =
    !!info &&
    (info.isEntry ||
      info.importers.some((importer) =>
        staticallyImportedByEntry(importer, getModuleInfo, [...stack, id]),
      ))
  staticReach.set(id, result)
  return result
}

// https://vite.dev/config/
export default defineConfig(({ mode }) => {
  // Not VITE_-prefixed on purpose: this only steers this config file's own
  // dev-server proxy, never shipped to client code (unlike VITE_* vars,
  // which Vite exposes in the built bundle). loadEnv (rather than plain
  // process.env) is what actually reads .env for a config-time value like
  // this — Vite only auto-loads .env into process.env for client code.
  const env = loadEnv(mode, __dirname, '')
  const apiProxyTarget = env.AGON_API_PROXY_TARGET || 'https://staging.get-agon.com'

  return {
  plugins: [
    react(),
    tailwindcss(),
    VitePWA({
      registerType: 'autoUpdate',
      includeAssets: ['favicon.ico', 'apple-touch-icon.png', 'masked-icon.svg'],
      manifest: {
        name: 'Agon App',
        short_name: 'Agon',
        description: 'Team management application',
        theme_color: '#ffffff',
        background_color: '#ffffff',
        display: 'standalone',
        icons: [
          {
            src: 'pwa-192x192.png',
            sizes: '192x192',
            type: 'image/png'
          },
          {
            src: 'pwa-512x512.png',
            sizes: '512x512',
            type: 'image/png'
          }
        ],
        // form_factor: 'wide' is required for the richer install UI on
        // desktop; a screenshot without it (narrow/mobile) is required for
        // the richer install UI on mobile. Chrome needs at least one of each.
        screenshots: [
          {
            src: 'screenshots/desktop-wide.png',
            sizes: '1280x800',
            type: 'image/png',
            form_factor: 'wide',
            label: 'Sign in to Agon on desktop'
          },
          {
            src: 'screenshots/mobile-narrow.png',
            sizes: '390x844',
            type: 'image/png',
            form_factor: 'narrow',
            label: 'Sign in to Agon on mobile'
          }
        ]
      },
      workbox: {
        // `wasm` is the shared scoring code, which offline live scoring runs.
        globPatterns: ['**/*.{js,css,html,ico,png,svg,wasm}'],
        // `runtime-env-*.js` holds the Supabase URL/key placeholders that the
        // container's entrypoint rewrites at startup (envsubst). It must NOT be
        // precached: workbox would otherwise serve the stale build-time copy from
        // Cache Storage and ignore the runtime-substituted file nginx serves —
        // which is exactly how an old Supabase project URL survived a redeploy.
        // Exclude it from the precache; the runtime route below only uses a cached copy when the network fails.
        globIgnores: ['**/runtime-env*.js'],
        // Also exclude /api/* from the SPA navigation fallback: without this,
        // a direct browser navigation to e.g. /api/docs (not in the precache)
        // is intercepted by the service worker and served the app shell
        // instead of hitting the backend, and the app's catch-all route then
        // bounces it to /feed. Only affects navigations (address bar/links),
        // not fetch() calls the already-loaded UI makes to the API.
        navigateFallbackDenylist: [/runtime-env/, /^\/api\//],
        runtimeCaching: [
          {
            urlPattern: /\/assets\/runtime-env.*\.js$/,
            // The whole app imports this file, so if it can't be fetched
            // (flaky connection on a cold open) nothing renders at all. Always
            // prefer the live copy, and fall back to the last one fetched.
            handler: 'NetworkFirst',
            options: {
              cacheName: 'runtime-env-cache',
              networkTimeoutSeconds: 5,
            },
          },
          // Cache API reads so a page that already fetched something once
          // can still show it offline (e.g. a cold reload with no
          // connection). NetworkFirst: prefer a live response whenever one
          // comes back, falling through to the last cached response only
          // when the network fails. GET-only — writes (POST/PUT/DELETE) are
          // never intercepted, so they always hit the network and fail
          // outright when offline rather than silently no-op'ing.
          {
            urlPattern: /^\/api\//,
            method: 'GET',
            handler: 'NetworkFirst',
            options: {
              cacheName: 'api-cache',
              networkTimeoutSeconds: 10,
              cacheableResponse: {
                statuses: [0, 200],
              },
              expiration: {
                maxEntries: 300,
                maxAgeSeconds: 60 * 60 * 24 * 7,
              },
            },
          },
        ],
      }
    })
  ],
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
  server: {
    // Pin the dev port so it stays stable — the Supabase Redirect URLs allowlist
    // and OAuth `redirectTo` (window.location.origin) must match it exactly, and
    // Vite otherwise drifts to 5174/5175 when 5173 is taken, breaking login.
    port: 5173,
    strictPort: true,
    proxy: {
      // Local dev proxies /api to the staging backend by default, so the UI
      // can run without a local agon_service. Set
      // AGON_API_PROXY_TARGET=http://localhost:7000 (agon_ui/.env) to point
      // at a local agon_service instead — see agon_ui/e2e/README.md's
      // "Running fully local" section.
      //
      // agon_service itself mounts routes at `/`, not `/api` — in every
      // other environment an ingress strips that prefix before the request
      // reaches it (see agon-api-ingress in agon_infra/index.ts). A local
      // agon_service has no ingress in front of it, so this proxy strips it
      // instead whenever pointed directly at one.
      '/api': {
        target: apiProxyTarget,
        changeOrigin: true,
        ...(env.AGON_API_PROXY_TARGET ? { rewrite: (path: string) => path.replace(/^\/api/, '') } : {}),
      }
    },
  },
  build: {
    rollupOptions: {
      output: {
        format: 'es',
        globals: {
          react: 'React',
          'react-dom': 'ReactDOM',
        },
        manualChunks(id, { getModuleInfo }) {
          if (/runtime-env.ts/.test(id)) {
            return 'runtime-env'
          }
          // Third-party code the app needs at startup goes in its own chunk
          // so its content hash (and the browser's cached copy) survives
          // deploys that only touch app code. Rollup's virtual helpers
          // (`\0commonjsHelpers.js` etc.) go with it: they're shared by CJS
          // deps, and leaving them in `index` would make `vendor` import
          // `index`, tying its hash to every app change.
          if (id.startsWith('\0')) {
            return 'vendor'
          }
          // Only deps the entry reaches through static imports, though: a
          // dep used only behind an `import()` (the lazy admin and legal pages)
          // is left to Rollup so it loads with the code that needs it rather
          // than at startup. Same check as Vite's deprecated
          // splitVendorChunkPlugin.
          if (id.includes('/node_modules/') && staticallyImportedByEntry(id, getModuleInfo)) {
            return 'vendor'
          }
        },
      },
    }
  },
  }
})
