<script setup lang="ts">
// 设置页：数据源（测试并保存 / 恢复自动探测）+ 导出策略（即时保存）+ 关于（真实版本与词表哈希）。
import { onMounted, ref } from "vue";
import { harnesses } from "../utils/harnesses";
import * as api from "../api";
import { toApiError, type AboutDto, type AppSettings, type SourceProbeDto } from "../api/types";
import { useAppStore } from "../stores/app";
import TlButton from "../components/ui/TlButton.vue";
import TlIcon from "../components/ui/TlIcon.vue";
import TlSkeleton from "../components/ui/TlSkeleton.vue";
import { useToast } from "../components/ui/useToast";
import SourceRow from "../components/settings/SourceRow.vue";
import StrategyCard from "../components/settings/StrategyCard.vue";
import ModelsCard from "../components/settings/ModelsCard.vue";
import AppearanceCard from "../components/settings/AppearanceCard.vue";
import AboutCard from "../components/settings/AboutCard.vue";
import ExportHistoryCard from "../components/settings/ExportHistoryCard.vue";

const app = useAppStore();
const toast = useToast();

const settings = ref<AppSettings | null>(null);
const probes = ref<SourceProbeDto[]>([]);
const about = ref<AboutDto | null>(null);
const loading = ref(true);
const error = ref<string | null>(null);
const aboutLoading = ref(true);
const strategySaving = ref(false);

function probeFor(harness: string): SourceProbeDto | null {
  return probes.value.find((p) => p.harness === harness) ?? null;
}

async function reloadProbes(): Promise<void> {
  try {
    probes.value = await api.probeSources();
  } catch {
    // 探测失败保留旧值，输入框仍可手动填写
  }
}

async function loadAbout(): Promise<void> {
  aboutLoading.value = true;
  try {
    about.value = await api.getAbout();
    app.about = about.value;
  } catch {
    // 关于信息失败不阻断页面
  } finally {
    aboutLoading.value = false;
  }
}

async function load(): Promise<void> {
  loading.value = true;
  error.value = null;
  try {
    const s = await api.getSettings();
    settings.value = s;
    app.setSettings(s);
  } catch (err) {
    error.value = toApiError(err).message;
  } finally {
    loading.value = false;
  }
  if (settings.value) {
    void reloadProbes();
    void loadAbout();
  }
}

onMounted(() => {
  void load();
});

async function refreshSettings(): Promise<void> {
  try {
    const s = await api.getSettings();
    settings.value = s;
    app.setSettings(s);
  } catch {
    // 忽略刷新失败（保存结果已由子组件确认）
  }
}

async function onSourceSaved(): Promise<void> {
  await refreshSettings();
  await app.refreshCount();
  void reloadProbes();
  const scanBusy = app.scan.running || app.scan.starting;
  if (scanBusy) {
    toast.show("已保存 · 下次扫描生效（当前扫描进行中，完成后请重新扫描）");
    return;
  }
  toast.show("已保存 · 下次扫描生效");
  try {
    await app.startScan();
  } catch {
    // 已有扫描任务时忽略
  }
}

async function onSourceReset(): Promise<void> {
  await refreshSettings();
  await reloadProbes();
  await app.refreshCount();
  const scanBusy = app.scan.running || app.scan.starting;
  toast.show("已恢复自动探测");
  if (!scanBusy) {
    try {
      await app.startScan();
    } catch {
      // 已有扫描任务时忽略
    }
  }
}

async function onStrategyChange(patch: Partial<AppSettings>): Promise<void> {
  if (!settings.value || strategySaving.value) return;
  strategySaving.value = true;
  try {
    const next = await api.updateSettings(patch as Record<string, unknown>);
    settings.value = next;
    app.setSettings(next);
    toast.show("已保存 · 影响后续导出");
  } catch (err) {
    // 保持旧值（控件绑定 settings，不回显失败值）
    toast.show(toApiError(err).message, "warn");
  } finally {
    strategySaving.value = false;
  }
}
</script>

<template>
  <section class="view" id="view-settings" aria-label="设置" data-testid="view-settings">
    <div class="page-head">
      <div>
        <h1 class="page-title">设置</h1>
        <p class="page-sub">默认本地处理，使用外部模型前按次确认。</p>
      </div>
    </div>

    <div v-if="loading && !settings" class="set-stack">
      <div v-for="i in 4" :key="i" class="card set-card sk-card">
        <div class="sk-stack">
          <TlSkeleton width="28%" height="15px" />
          <TlSkeleton width="100%" height="34px" radius="10px" />
          <TlSkeleton width="100%" height="34px" radius="10px" />
        </div>
      </div>
    </div>

    <div v-else-if="error && !settings" class="set-stack">
      <div class="card pad" data-testid="settings-error">
        <div class="err-box">
          <TlIcon name="warn" />
          <div>
            <div>{{ error }}</div>
            <TlButton size="sm" variant="plain" style="margin-top: 8px" data-testid="settings-retry" @click="load">
              重试
            </TlButton>
          </div>
        </div>
      </div>
    </div>

    <div v-else-if="settings" class="set-stack">
      <div class="card set-card" data-testid="source-card">
        <div class="set-head">
          <TlIcon name="folder" />
          <h3>数据源</h3>
          <span>只读访问 · 每 15 秒检查 Codex 和 Claude 的会话更新</span>
        </div>
        <SourceRow
          v-for="source in harnesses"
          :key="source.id"
          :harness="source.id"
          :title="source.label + ' 数据根'"
          :desc="source.desc"
          :setting-value="settings[`${source.id}_root`] ?? null"
          :probe="probeFor(source.id)"
          :disabled="loading"
          @saved="onSourceSaved"
          @reset="onSourceReset"
        />
      </div>

      <StrategyCard
        :settings="settings"
        :disabled="strategySaving"
        @change="onStrategyChange"
      />

      <ModelsCard />

      <AppearanceCard />

      <AboutCard :about="about" :loading="aboutLoading" />

      <ExportHistoryCard />
    </div>
  </section>
</template>
