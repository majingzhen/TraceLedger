<script setup lang="ts">
// 首页：问候与扫描态、双入口卡、数据源（骨架 / 引导 / 状态）、最近 4 条会话。
import { computed, onMounted, ref, watch } from "vue";
import { harnesses, harnessInfo } from "../utils/harnesses";
import * as api from "../api";
import type { SessionEntry, SourceProbeDto } from "../api/types";
import { toApiError } from "../api/types";
import { useAppStore } from "../stores/app";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import TlButton from "../components/ui/TlButton.vue";
import TlSkeleton from "../components/ui/TlSkeleton.vue";
import TlEmpty from "../components/ui/TlEmpty.vue";
import TlIcon from "../components/ui/TlIcon.vue";
import TlBadge from "../components/ui/TlBadge.vue";
import HarnessBadge from "../components/common/HarnessBadge.vue";
import StatusBadge from "../components/common/StatusBadge.vue";
import { useToast } from "../components/ui/useToast";
import { formatListTime, formatRelativeTime, greeting, harnessLabel } from "../utils/format";

const app = useAppStore();
const ui = useUiStore();
const wizard = useWizardStore();
const toast = useToast();

const sources = ref<SourceProbeDto[] | null>(null);
const probeError = ref<string | null>(null);
const sessions = ref<SessionEntry[]>([]);
const counts = ref({ all: 0, parsed: 0, archived: 0, failed: 0 });
const scannedAt = ref<string | null>(null);
const listLoading = ref(false);
const listLoaded = ref(false);
const nowTick = ref(Date.now());

const scanning = computed(() => app.scan.running || app.scan.starting);
const scanPercent = computed(() => {
  const t = app.scan.total;
  if (!t) return 0;
  return Math.min(100, Math.round((app.scan.done / t) * 100));
});
const scanLabel = computed(() => harnessLabel(app.scan.harness || ""));

const subtitle = computed(() => {
  if (!scannedAt.value) return "尚未扫描 · 默认本地处理";
  const base = `最近扫描于 ${formatRelativeTime(scannedAt.value, nowTick.value)} · 本地共 ${counts.value.all} 个会话`;
  return counts.value.archived > 0 ? `${base}，其中 ${counts.value.archived} 个仅归档` : base;
});

const recent7 = computed(() => {
  const cutoff = nowTick.value - 7 * 24 * 3600 * 1000;
  return sessions.value.filter((s) => s.started_at && new Date(s.started_at).getTime() >= cutoff).length;
});

const recent = computed(() => sessions.value.slice(0, 4));

const showGuide = computed(() => {
  if (!sources.value) return false;
  if (sources.value.length === 0) return true;
  return sources.value.every((s) => s.status === "not_found" || s.status === "unreadable");
});

function sourceOf(harness: string): SourceProbeDto {
  const found = sources.value?.find((s) => s.harness === harness);
  if (found) return found;
  const fallbackRoot = harnessInfo(harness)?.root ?? "";
  return {
    harness,
    root: fallbackRoot,
    roots: [fallbackRoot],
    root_source: "default",
    status: "not_found",
    session_count: 0,
    archived_count: 0,
    failed_count: 0,
    reason: null,
    from_index: false,
  };
}

const cards = computed(() => harnesses.map((tool) => {
  const src = sourceOf(tool.id);
  return { tool, src, badge: sourceBadge(src), detail: sourceDetail(src) };
}));

function sourceBadge(src: SourceProbeDto): { tone: "green" | "gray" | "red"; label: string; dot: boolean } {
  if (src.status === "found") return { tone: "green", label: "已发现", dot: true };
  if (src.status === "unreadable") return { tone: "red", label: "不可读", dot: true };
  return { tone: "gray", label: "未发现", dot: false };
}

function sourceDetail(src: SourceProbeDto): { tone: "green" | "orange" | "red"; label: string } {
  if (src.status !== "found") return { tone: "green", label: "" };
  const a = src.archived_count;
  const f = src.failed_count;
  if (f > 0 && a > 0) return { tone: "orange", label: `${a} 个仅归档 · ${f} 个失败` };
  if (f > 0) return { tone: "red", label: `${f} 个失败` };
  if (a > 0) return { tone: "orange", label: `${a} 个仅归档` };
  return { tone: "green", label: "全部可解析" };
}

async function loadProbes(): Promise<void> {
  probeError.value = null;
  try {
    sources.value = await api.probeSources();
  } catch (err) {
    probeError.value = toApiError(err).message;
    sources.value = harnesses.map((tool) => sourceOf(tool.id));
  }
}

async function loadList(): Promise<void> {
  listLoading.value = true;
  try {
    const res = await api.listSessions({});
    sessions.value = res.sessions;
    counts.value = res.counts;
    scannedAt.value = res.scanned_at ?? null;
    listLoaded.value = true;
    app.sessionCount = res.total;
    nowTick.value = Date.now();
  } catch (err) {
    if (!listLoaded.value) {
      toast.show(toApiError(err).message, "warn");
    }
  } finally {
    listLoading.value = false;
  }
}

async function refreshAll(): Promise<void> {
  await Promise.all([loadProbes(), loadList()]);
}

async function rescan(): Promise<void> {
  if (scanning.value) return;
  try {
    await app.startScan();
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}

async function cancelScan(): Promise<void> {
  await app.cancelScan();
}

function goSessions(): void {
  ui.navigate("sessions");
}

function goSettings(): void {
  ui.navigate("settings");
}

function openRecent(entry: SessionEntry): void {
  ui.goDetail(entry.id, "p-timeline");
}

async function startExportFlow(): Promise<void> {
  const settings = await app.ensureSettings();
  const ok = wizard.startNew(settings.default_profile);
  // 导出售出运行中（步 5）时忽略并停留在当前页
  if (!ok) return;
  ui.navigate("wizard", { step: 1, profile: wizard.profile });
}

watch(() => app.traceChanges, refreshAll);

watch(
  () => app.scan.doneTick,
  async () => {
    const done = app.scan.lastDone;
    if (!done) return;
    if (done.summary.cancelled) {
      toast.show("已取消扫描");
      return;
    }
    const s = done.summary;
    const extra = s.failed > 0 ? ` · ${s.failed} 个失败` : "";
    toast.show(`扫描完成 · 新增 ${s.added} · 更新 ${s.updated}${extra}`);
    await refreshAll();
  },
);

onMounted(async () => {
  app.bindScanListeners();
  await refreshAll();
  if (!app.autoScanAttempted && listLoaded.value && counts.value.all === 0 && !scannedAt.value) {
    app.autoScanAttempted = true;
    await rescan();
  }
});
</script>

<template>
  <section class="view" id="view-home" aria-label="首页" data-testid="view-home">
    <div class="page-head">
      <div>
        <h1 class="page-title">{{ greeting() }}</h1>
        <p class="page-sub" data-testid="home-subtitle">{{ subtitle }}</p>
      </div>
      <div class="page-actions">
        <TlButton variant="primary" icon="folder" data-testid="home-tasks" @click="ui.navigate('tasks')">
          制作交付包
        </TlButton>
        <TlButton
          variant="tint"
          icon="refresh"
          data-testid="home-rescan"
          :disabled="scanning"
          @click="rescan"
        >
          {{ scanning ? "扫描中" : "重新扫描" }}
        </TlButton>
      </div>
    </div>

    <div v-if="app.scan.running" class="scan-bar" data-testid="home-scan-progress">
      <span class="scan-label">
        正在扫描 {{ scanLabel }}（{{ app.scan.done }}/{{ app.scan.total }}）
      </span>
      <span class="scan-progress"><i :style="{ width: scanPercent + '%' }"></i></span>
      <TlButton size="sm" variant="plain" data-testid="home-scan-cancel" @click="cancelScan">取消</TlButton>
    </div>

    <div class="hero">
      <button class="hero-card hero-a" type="button" data-testid="home-hero-sessions" @click="goSessions">
        <div class="hero-top">
          <div class="squircle tone-blue"><TlIcon name="list" /></div>
          <div class="eyebrow">用途 A · 个人工作台</div>
        </div>
        <h3 class="hero-title">复盘我的 AI 工作</h3>
        <p class="hero-desc">回看每一次会话的步骤、工具调用与文件变更，学习被验证过的有效路径，也能查清失败到底出在哪一步。</p>
        <div class="hero-foot">
          <span class="hero-meta">
            {{ listLoaded ? counts.all : "…" }} 个会话<i></i>近 7 天新增 {{ listLoaded ? recent7 : "…" }} 个
          </span>
          <span class="circle-btn"><TlIcon name="arrow-r" /></span>
        </div>
      </button>

      <button class="hero-card hero-b" type="button" data-testid="home-hero-export" @click="startExportFlow">
        <div class="hero-top">
          <div class="squircle"><TlIcon name="export" /></div>
          <div class="eyebrow">用途 B · 数据资产出口</div>
          <span class="hero-tag"><TlIcon name="shield" />强制脱敏导出</span>
        </div>
        <h3 class="hero-title">导出脱敏数据包</h3>
        <p class="hero-desc">统一规则抹去 PII、凭证与业务敏感词，产出结构完整、可直接交付的轨迹包。</p>
        <div class="hero-foot">
          <span class="pill-white">开始导出<TlIcon name="arrow-r" /></span>
          <span class="hero-meta">标注档 · 全链路强制脱敏</span>
        </div>
      </button>
    </div>

    <div class="sec">
      <div class="sec-head">
        <h2 class="sec-title">数据源</h2>
        <TlButton variant="ghost" size="sm" data-testid="home-manage-sources" @click="goSettings">
          管理数据源<TlIcon name="chev-r" />
        </TlButton>
      </div>

      <div v-if="sources === null" class="src-grid" data-testid="home-sources-skeleton">
        <div v-for="i in 2" :key="i" class="card src-card">
          <TlSkeleton width="38px" height="38px" radius="11px" />
          <div class="src-main sk-stack">
            <TlSkeleton width="46%" height="14px" />
            <TlSkeleton width="70%" height="11px" />
          </div>
          <div class="src-stat sk-stack">
            <TlSkeleton width="54px" height="20px" />
            <TlSkeleton width="76px" height="20px" radius="999px" />
          </div>
        </div>
      </div>

      <div v-else-if="showGuide" class="card pad" data-testid="home-source-guide">
        <div class="sec-title" style="margin-bottom: 6px">还没有发现本地数据源</div>
        <p class="page-sub" style="margin-top: 0">
          可在设置中指定 DSH、WorkBuddy、Codex 或 Claude 的会话目录。
        </p>
        <div class="wiz-btns">
          <TlButton variant="primary" icon="gear" data-testid="home-go-settings" @click="goSettings">去设置</TlButton>
        </div>
      </div>

      <template v-else>
        <div class="src-grid" data-testid="home-sources">
          <div
            v-for="{ tool, src, badge, detail } in cards"
            :key="tool.id"
            class="card src-card"
            :data-testid="'home-source-' + tool.short"
          >
            <div class="src-ico" :class="tool.short">{{ tool.mark }}</div>
            <div class="src-main">
              <div class="src-name">
                {{ tool.label }}
                <TlBadge :tone="badge.tone" :dot="badge.dot">{{ badge.label }}</TlBadge>
              </div>
              <div class="src-path" :title="src.root">{{ src.root }}</div>
              <div v-if="src.status === 'unreadable' && src.reason" class="src-reason">{{ src.reason }}</div>
            </div>
            <div class="src-stat">
              <div class="src-num">{{ src.session_count }}<small>个会话</small></div>
              <TlBadge v-if="detail.label" :tone="detail.tone">{{ detail.label }}</TlBadge>
              <button
                v-if="src.status !== 'found'"
                class="src-link"
                type="button"
                :data-testid="'home-' + tool.short + '-go-settings'"
                @click="goSettings"
              >去设置</button>
            </div>
          </div>
        </div>
        <p v-if="probeError" class="src-reason" style="margin-top: 8px">{{ probeError }}</p>
      </template>
    </div>

    <div class="sec">
      <div class="sec-head">
        <h2 class="sec-title">最近会话</h2>
        <TlButton variant="ghost" size="sm" data-testid="home-view-all" @click="goSessions">
          查看全部<TlIcon name="chev-r" />
        </TlButton>
      </div>
      <div class="card list-card" data-testid="home-recent">
        <div v-if="listLoading && !listLoaded" class="sk-stack" style="padding: 16px 20px">
          <TlSkeleton v-for="i in 3" :key="i" width="100%" height="38px" radius="10px" />
        </div>
        <template v-else-if="recent.length > 0">
          <div
            v-for="item in recent"
            :key="item.id"
            class="row recent-row"
            data-testid="home-recent-row"
            role="button"
            tabindex="0"
            @click="openRecent(item)"
            @keydown.enter="openRecent(item)"
          >
            <div class="row-main">
              <div class="row-title" :title="item.title">{{ item.title }}</div>
              <div class="row-sub">{{ item.summary }}</div>
            </div>
            <HarnessBadge :harness="item.harness" />
            <span class="row-time">{{ formatListTime(item.started_at) }}</span>
            <StatusBadge :status="item.status" :error="item.error" />
            <TlIcon name="chev-r" />
          </div>
        </template>
        <TlEmpty v-else title="还没有会话记录" desc="重新扫描试试" />
      </div>
    </div>
  </section>
</template>
