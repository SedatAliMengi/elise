import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// The phone page. Built into dist/phone, which Elise carries inside her and
// serves to the paired phone (src-tauri/src/phone.rs).
export default defineConfig({
  root: import.meta.dirname,
  plugins: [react()],
  clearScreen: false,
  build: { outDir: "../dist/phone", emptyOutDir: true, target: "es2022" },
});
