import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// In dev, the UI runs on :1420 and proxies the studio server (kaer-studio serve, default :4777).
// Every server path is proxied, /auth included, so the session cookie
// (`kaer_session_<port>`) a sign-in link (/auth?code=…) sets is first-party for
// this page.
const server = process.env.KAER_SERVER ?? "http://127.0.0.1:4777";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    proxy: {
      "/api": server,
      "/assets": server,
      "/layers": server,
      "/files": server,
      "/auth": server,
      "/mcp": server,
      "/events": { target: server.replace(/^http/, "ws"), ws: true },
    },
  },
  build: {
    target: "es2022",
    outDir: "dist",
    // Not "assets": the server serves project assets at /assets/:project/:hash.
    assetsDir: "_app",
    emptyOutDir: true,
    chunkSizeWarningLimit: 1500,
  },
});
