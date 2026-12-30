<script setup lang="ts">
// 应用壳：毛玻璃侧栏、hash 路由出口、主题切换、全局 Toast 与扫描事件监听。
import { computed, onBeforeUnmount, onMounted } from "vue";
import { beforeWindowClose, getDeliveryResult, harborActive } from "./api";
import { useUiStore, THEME_LABELS } from "./stores/ui";
import { useWizardStore } from "./stores/wizard";
import { useTasksStore } from "./stores/tasks";
import { useAppStore } from "./stores/app";
import type { ViewName } from "./router";
import TlIcon from "./components/ui/TlIcon.vue";
import TlToast from "./components/ui/TlToast.vue";
import { useToast } from "./components/ui/useToast";
import HomeView from "./views/HomeView.vue";
import TasksView from "./views/TasksView.vue";
import TaskView from "./views/TaskView.vue";
import SessionsView from "./views/SessionsView.vue";
import DetailView from "./views/DetailView.vue";
import WizardView from "./views/WizardView.vue";
import RulesView from "./views/RulesView.vue";
import SettingsView from "./views/SettingsView.vue";

const ui = useUiStore();
const app = useAppStore();
const wizard = useWizardStore();
const tasks = useTasksStore();
let monitor: ReturnType<typeof setInterval> | undefined;
let closeListener: Promise<() => void> | undefined;

async function readyToClose() {
  await tasks.settle();
  if ((tasks.dirty || tasks.pendingFile) && !(await tasks.save())) {
    toast.show("草稿保存失败，请处理提示后再关闭", "warn");
    return false;
  }
  for (const { preview } of tasks.deliveries.values()) {
    const result = await getDeliveryResult(preview.job_id).catch(() => null);
    if (result?.status === "running") {
      toast.show("正在导出，请等待完成或取消导出后再关闭", "info");
      return false;
    }
  }
  if (await harborActive().catch(() => false)) {
    toast.show("Harbor 正在运行，请等待完成或取消运行后再关闭", "info");
    return false;
  }
  return true;
}

function checkTraces(): void {
  // 预检和导出期间沿用本批次的索引。
  if (!wizard.running && !(ui.route.view === "wizard" && wizard.step === 4)) app.refreshTraces();
}

const toast = useToast();

const navItems: Array<{ view: ViewName; label: string; icon: string; group: "work" | "config" }> = [
  { view: "home", label: "首页", icon: "home", group: "work" },
  { view: "tasks", label: "任务制作", icon: "folder", group: "work" },
  { view: "sessions", label: "会话", icon: "list", group: "work" },
  { view: "wizard", label: "导出向导", icon: "export", group: "work" },
  { view: "rules", label: "规则与词表", icon: "rules", group: "config" },
  { view: "settings", label: "设置", icon: "gear", group: "config" },
];

const workItems = navItems.filter((n) => n.group === "work");
const configItems = navItems.filter((n) => n.group === "config");

const versionLine = computed(() => {
  const a = app.about;
  if (!a) return { version: "版本 1.0.0", ruleset: "ruleset v1.3.0" };
  const raw = a.ruleset_version || "1.3.0";
  const ruleset = raw.startsWith("v") ? raw : `v${raw}`;
  return { version: `版本 ${a.app_version}`, ruleset: `ruleset ${ruleset}` };
});

const themeIcon = computed(() => (ui.effectiveTheme === "dark" ? "moon" : "sun"));
const themeTitle = computed(() => `外观：${THEME_LABELS[ui.preference]}（点击切换）`);

function isActive(view: ViewName): boolean {
  if (view === "tasks") return ui.route.view === "tasks" || ui.route.view === "task";
  if (view === "sessions") return ui.route.view === "sessions" || ui.route.view === "detail";
  return ui.route.view === view;
}

async function go(view: ViewName): Promise<void> {
  if (ui.route.view === view) return;
  if (ui.route.view === "task" && (tasks.busy || !(await tasks.save()))) return;
  // 侧栏导航保留向导当前状态（步 1–5 与已选会话），WizardView 挂载后会重新同步 hash
  ui.navigate(view);
}

function toggleTheme(): void {
  const next = ui.cycleTheme();
  toast.show(`外观：${THEME_LABELS[next]}`);
}

onMounted(() => {
  closeListener = beforeWindowClose(readyToClose);
  ui.init();
  void ui.hydrateTheme();
  app.bindScanListeners();
  void app.loadAbout();
  void app.refreshCount();
  checkTraces();
  monitor = setInterval(checkTraces, 15_000);
  window.addEventListener("focus", checkTraces);
});

onBeforeUnmount(() => {
  void closeListener?.then((unlisten) => unlisten());
  clearInterval(monitor);
  window.removeEventListener("focus", checkTraces);
  ui.dispose();
});
</script>

<template>
  <div class="app-shell" data-testid="app-root">
    <aside class="sidebar" aria-label="主导航">
      <div class="brand">
        <div class="brand-logo"><TlIcon name="trace" /></div>
        <div class="brand-text">
          <div class="brand-name">轨迹账本</div>
          <div class="brand-sub">TRACELEDGER</div>
        </div>
      </div>

      <div class="nav-label">工作台</div>
      <button
        v-for="item in workItems"
        :key="item.view"
        type="button"
        class="nav-item"
        :class="{ on: isActive(item.view) }"
        :title="item.label"
        :aria-label="item.label"
        :aria-current="isActive(item.view) ? 'page' : undefined"
        :data-testid="`nav-${item.view}`"
        @click="go(item.view)"
      >
        <TlIcon :name="item.icon" />
        <span>{{ item.label }}</span>
        <span v-if="item.view === 'sessions'" class="cnt">{{ app.sessionCount }}</span>
      </button>

      <div class="nav-label">配置</div>
      <button
        v-for="item in configItems"
        :key="item.view"
        type="button"
        class="nav-item"
        :class="{ on: isActive(item.view) }"
        :title="item.label"
        :aria-label="item.label"
        :aria-current="isActive(item.view) ? 'page' : undefined"
        :data-testid="`nav-${item.view}`"
        @click="go(item.view)"
      >
        <TlIcon :name="item.icon" />
        <span>{{ item.label }}</span>
      </button>

      <div class="sidebar-foot">
        <div class="privacy-card">
          <TlIcon name="lock" />
          <div>
            <b>本地优先</b>
            <span>默认本地处理，使用外部模型前按次确认。</span>
          </div>
        </div>
        <div class="side-ver">
          <span>{{ versionLine.version }}</span>
          <span>{{ versionLine.ruleset }}</span>
          <button
            type="button"
            class="theme-toggle"
            data-testid="theme-toggle"
            :title="themeTitle"
            :aria-label="themeTitle"
            @click="toggleTheme"
          >
            <TlIcon :name="themeIcon" />{{ THEME_LABELS[ui.preference] }}
          </button>
        </div>
      </div>
    </aside>

    <div class="view-host">
      <HomeView v-if="ui.route.view === 'home'" />
      <TasksView v-else-if="ui.route.view === 'tasks'" />
      <TaskView v-else-if="ui.route.view === 'task' && ui.route.id" :key="ui.route.id" :task-id="ui.route.id" />
      <SessionsView v-else-if="ui.route.view === 'sessions'" />
      <DetailView v-else-if="ui.route.view === 'detail'" />
      <WizardView v-else-if="ui.route.view === 'wizard'" />
      <RulesView v-else-if="ui.route.view === 'rules'" />
      <SettingsView v-else-if="ui.route.view === 'settings'" />
      <TlToast />
    </div>
  </div>
</template>
