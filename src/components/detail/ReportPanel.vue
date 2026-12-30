<script setup lang="ts">
// 详情「报告」Tab：最近一次导出记录的摘要 + 查看 JSON 原件（产物目录不存在时禁用并提示）。
import { computed, onMounted, ref, watch } from "vue";
import * as api from "../../api";
import { toApiError, type HistoryEntry } from "../../api/types";
import { useAppStore } from "../../stores/app";
import { useUiStore } from "../../stores/ui";
import { useWizardStore } from "../../stores/wizard";
import TlIcon from "../ui/TlIcon.vue";
import TlEmpty from "../ui/TlEmpty.vue";
import TlButton from "../ui/TlButton.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import TlModal from "../ui/TlModal.vue";
import ReportSummary from "../report/ReportSummary.vue";
import { useToast } from "../ui/useToast";
import { copyText, formatDateTime, shortHash4 } from "../../utils/format";

const props = defineProps<{ sessionId: string }>();
const ui = useUiStore();
const app = useAppStore();
const wizard = useWizardStore();
const toast = useToast();

const loading = ref(true);
const error = ref<string | null>(null);
const history = ref<HistoryEntry | null>(null);
const loaded = ref(false);

const jsonOpen = ref(false);
const jsonText = ref("");
const jsonLoading = ref(false);
const jsonBlocked = ref(false);
const jsonBlockReason = ref("产物目录已不存在，仅显示历史摘要");

const jobName = computed(() => {
  const h = history.value;
  if (!h) return "";
  if (h.job_dir) {
    const parts = h.job_dir.replace(/\\/g, "/").split("/").filter(Boolean);
    if (parts.length > 0) return parts[parts.length - 1];
  }
  return h.job_id;
});

async function load(): Promise<void> {
  loading.value = true;
  error.value = null;
  jsonBlocked.value = false;
  jsonBlockReason.value = "产物目录已不存在，仅显示历史摘要";
  try {
    history.value = await api.getLatestReport(props.sessionId);
    loaded.value = true;
  } catch (err) {
    error.value = toApiError(err).message;
  } finally {
    loading.value = false;
  }
}

async function goExport(): Promise<void> {
  try {
    const settings = await app.ensureSettings();
    wizard.enterWithSelection([props.sessionId], settings.default_profile);
    ui.navigate("wizard", { step: 2, profile: wizard.profile });
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}

async function openJson(): Promise<void> {
  const h = history.value;
  if (!h || jsonLoading.value) return;
  if (jsonBlocked.value) {
    toast.show(jsonBlockReason.value, "warn");
    return;
  }
  if (!h.job_dir) {
    jsonBlocked.value = true;
    jsonBlockReason.value = "产物目录已不存在，仅显示历史摘要";
    toast.show(jsonBlockReason.value, "warn");
    return;
  }
  jsonLoading.value = true;
  try {
    const raw = await api.readReportJson(h.job_id);
    let pretty = raw;
    try {
      pretty = JSON.stringify(JSON.parse(raw), null, 2);
    } catch {
      // 非 JSON 时原样展示
    }
    jsonText.value = pretty;
    jsonOpen.value = true;
  } catch (err) {
    const message = toApiError(err).message || "产物目录已不存在，仅显示历史摘要";
    jsonBlocked.value = true;
    jsonBlockReason.value = "产物目录已不存在，仅显示历史摘要";
    toast.show(message, "warn");
  } finally {
    jsonLoading.value = false;
  }
}

function copyJson(): void {
  copyText(jsonText.value);
  toast.show("已复制 JSON 内容");
}

watch(
  () => props.sessionId,
  () => {
    jsonOpen.value = false;
    history.value = null;
    loaded.value = false;
    void load();
  },
);

onMounted(() => {
  void load();
});
</script>

<template>
  <div class="panel on" id="p-report" data-testid="panel-report">
    <div v-if="loading && !loaded" class="card pad">
      <div class="sk-stack">
        <TlSkeleton width="46%" height="20px" />
        <TlSkeleton width="100%" height="64px" radius="14px" />
        <TlSkeleton width="100%" height="84px" radius="14px" />
      </div>
    </div>

    <div v-else-if="error" class="err-box">
      <TlIcon name="warn" />
      <div>
        <div>{{ error }}</div>
        <TlButton size="sm" variant="plain" style="margin-top: 8px" @click="load">重试</TlButton>
      </div>
    </div>

    <TlEmpty
      v-else-if="!history"
      title="本会话尚未导出"
      desc="导出后可在此查看整包复扫结果与六类脱敏命中摘要。"
    >
      <TlButton variant="tint" size="sm" data-testid="report-go-export" @click="goExport">
        去导出
      </TlButton>
    </TlEmpty>

    <template v-else>
      <ReportSummary
        :report="history.report"
        :show-json-button="true"
        :json-disabled="jsonBlocked || !history.job_dir"
        :json-disabled-reason="jsonBlockReason"
        :time="history.time"
        @view-json="openJson"
      />
      <div class="report-foot" data-testid="report-history-meta">
        <span>导出于 {{ formatDateTime(history.time) }}</span>
        <span>·</span>
        <span class="mono">{{ jobName }}</span>
        <span>·</span>
        <span>档位 {{ history.profile }}</span>
        <span>·</span>
        <span>词表哈希 {{ shortHash4(history.lexicon_hash) }}</span>
        <span v-if="history.status === 'failed'" class="badge b-red">最近一次导出失败</span>
      </div>
    </template>

    <TlModal
      :open="jsonOpen"
      title="redact_report.json"
      width="780px"
      data-testid="report-json-modal"
      @update:open="jsonOpen = $event"
    >
      <pre class="code json-pre" data-testid="report-json-text">{{ jsonText }}</pre>
      <template #footer>
        <TlButton variant="plain" icon="copy" @click="copyJson">复制</TlButton>
        <TlButton variant="primary" @click="jsonOpen = false">关闭</TlButton>
      </template>
    </TlModal>
  </div>
</template>
