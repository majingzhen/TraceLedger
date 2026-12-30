import { createApp } from "vue";
import { createPinia } from "pinia";
import App from "./App.vue";
import "./styles/base.css";
import { useUiStore } from "./stores/ui";

const pinia = createPinia();
const app = createApp(App);
app.use(pinia);
// 挂载前应用主题与路由，并读取 config.json 中持久化的主题，避免首屏闪烁
const ui = useUiStore(pinia);
ui.init();
void Promise.race([
  ui.hydrateTheme(),
  new Promise<void>((resolve) => setTimeout(resolve, 600)),
]).finally(() => {
  app.mount("#app");
});
