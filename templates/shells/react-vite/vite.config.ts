import react from "@vitejs/plugin-react";
import { pactbox } from "@pactbox/unplugin/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [pactbox(), react()],
});
