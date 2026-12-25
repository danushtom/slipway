import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  server: {
    // The Host header is passed through unchanged: the server compares it with Origin.
    proxy: Object.fromEntries(["/api", "/git", "/mcp", "/.well-known"].map((path) => [path, { target: "http://127.0.0.1:4000", changeOrigin: false }])),
  },
});
