import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**", "**/crates/**"],
    },
  },
  build: {
    chunkSizeWarningLimit: 750,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes("node_modules")) {
            if (id.includes("skinview3d")) {
              return "skinview-vendor";
            }
            if (id.includes("/three/") || id.includes("\\three\\")) {
              return "three-vendor";
            }
            if (
              id.includes("react-dom") ||
              id.includes("/react/") ||
              id.includes("\\react\\") ||
              id.includes("scheduler")
            ) {
              return "react-vendor";
            }
            if (
              id.includes("@tanstack") ||
              id.includes("zustand") ||
              id.includes("@tauri-apps") ||
              id.includes("lucide-react")
            ) {
              return "app-vendor";
            }
          }
          return undefined;
        },
      },
    },
  },
});
