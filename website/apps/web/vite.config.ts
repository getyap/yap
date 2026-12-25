import { relative, resolve } from "node:path"
import { fileURLToPath } from "node:url"
import tailwindcss from "@tailwindcss/vite"
import react from "@vitejs/plugin-react"
import { defineConfig, normalizePath } from "vite"

// https://vite.dev/config/
export default defineConfig({
  plugins: [
    react(),
    tailwindcss(),
    {
      name: "preload-hero-fonts",
      transformIndexHtml: {
        order: "pre",
        handler(_, { server }) {
          // Serve hoisted fonts from the same URLs as the CSS. Vite hashes them at build time.
          return ["geist", "mona-sans"].map((font) => {
            const url = import.meta.resolve(
              `@fontsource-variable/${font}/files/${font}-latin-wght-normal.woff2`
            )
            const file = normalizePath(fileURLToPath(url))
            const href = server
              ? `/@fs/${file}`
              : normalizePath(relative(import.meta.dirname, file))
            return {
              tag: "link",
              attrs: { rel: "preload", as: "font", href, crossorigin: true },
            }
          })
        },
      },
    },
  ],
  resolve: {
    alias: {
      "@": resolve(import.meta.dirname, "./src"),
    },
  },
})
