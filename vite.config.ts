import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri expects a fixed port and fails if it's taken.
export default defineConfig({
  root: "ui",
  plugins: [react()],
  clearScreen: false,
  server: { port: 5173, strictPort: true, host: "localhost" },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "safari16",
    // No inline assets: the CSP has no data: for fonts or scripts.
    assetsInlineLimit: 0,
  },
  envPrefix: ["VITE_"],
});
