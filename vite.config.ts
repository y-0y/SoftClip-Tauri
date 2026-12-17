import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'
export default defineConfig({
  server: {watch: {ignored: ['**/screens/**','**/isolated/**','**/src-tauri/target/**','**/preview/**']}},
  plugins: [vue(), tailwindcss()] })
