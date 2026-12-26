import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin, type ProxyOptions } from "vite";

const api = process.env.PROOFCELL_API ?? "http://127.0.0.1:7878";
const token = process.env.PROOFCELL_TOKEN;
const port = Number(process.env.PROOFCELL_UI_PORT ?? 5173);

/**
 * The API refuses foreign `Host` and `Origin` headers. The proxy presents itself
 * as the server's own origin, but only for requests that really come from this
 * dev server: a foreign page's Origin is passed through so the API refuses it.
 */
const proxy: ProxyOptions = {
  target: api,
  changeOrigin: true,
  configure(server) {
    server.on("proxyReq", (proxyReq, req) => {
      const origin = req.headers.origin;
      const sameOrigin = !origin || new URL(origin).host === req.headers.host;
      if (origin && sameOrigin) proxyReq.setHeader("origin", api);
      // The token from the server's start link. Never lent to another site's request.
      const site = req.headers["sec-fetch-site"];
      if (token && sameOrigin && (!site || site === "same-origin" || site === "none")) {
        proxyReq.setHeader("authorization", `Bearer ${token}`);
      }
    });
  },
};

/**
 * Production only (the dev server needs inline scripts): nothing loads from or
 * talks to another host, even if a hostile string slipped into the DOM.
 */
const csp: Plugin = {
  name: "proofcell-csp",
  apply: "build",
  transformIndexHtml: () => [
    {
      tag: "meta",
      injectTo: "head-prepend",
      attrs: {
        "http-equiv": "Content-Security-Policy",
        content:
          "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; worker-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'",
      },
    },
  ],
};

/**
 * Monaco carries a copy of DOMPurify 3.4.17, which has published flaws, inside its own files. The
 * package of the same name takes its place (`alias` below); the build stops if the copy is back.
 */
const purify: Plugin = {
  name: "proofcell-purify",
  apply: "build",
  load(id) {
    if (/monaco-editor.*[\\/]dompurify[\\/]dompurify\.js/.test(id)) throw new Error(`Monaco's own DOMPurify is in the bundle: ${id}`);
  },
};

export default defineConfig({
  plugins: [react(), tailwindcss(), csp, purify],
  resolve: { alias: [{ find: /^\.\/dompurify\/dompurify\.js$/, replacement: "dompurify" }] },
  server: { host: "127.0.0.1", port, strictPort: true, proxy: { "/api": proxy } },
  preview: { host: "127.0.0.1", port, strictPort: true, proxy: { "/api": proxy } },
  build: { outDir: "dist", emptyOutDir: true, chunkSizeWarningLimit: 3000 },
});
