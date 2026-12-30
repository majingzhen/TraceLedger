<script setup lang="ts">
// 设置页底部「导出历史」卡：时间倒序分页（每次 20 条）、打开产物目录、跳转报告、清除历史。
import { onMounted, ref } from "vue";
import * as api from "../../api";
import { toApiError, type ExportHistoryItem } from "../../api/types";
import { useUiStore } from "../../stores/ui";
import TlIcon from "../ui/TlIcon.vue";
import TlBadge from "../ui/TlBadge.vue";
import TlButton from "../ui/TlButton.vue";
import TlEmpty from "../ui/TlEmpty.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import TlModal from "../ui/TlModal.vue";
import { useToast } from "../ui/useToast";
import { formatDateTime } from "../../utils/format";

const PAGE_SIZE = 20;

const ui = useUiStore();
const toast = useToast();

const entries = ref<ExportHistoryItem[]>([]);
const total = ref(0);
const loading = ref(true);
const loadingMore = ref(false);
const clearing = ref(false);
const error = ref<string | null>(null);
const clearOpen = ref(false);

async function load(): Promise<void> {
  loading.value = true;
  error.value = null;
  try {
    const page = await api.listExportHistory(PAGE_SIZE, 0);
    entries.value = page.entries;
    total.value = page.total;
  } catch (err) {
    error.value = toApiError(err).message;
  } finally {
    loading.value = false;
  }
}

async function loadMore(): Promise<void> {
  if (loadingMore.value || entries.value.length >= total.value) return;
  loadingMore.value = true;
  try {
    const page = await api.listExportHistory(PAGE_SIZE, entries.value.length);
    const seen = new Set(entries.value.map((e) => `${e.job_id}:${e.time}`));
    for (const item of page.entries) {
      const key = `${item.job_id}:${item.time}`;
      if (!seen.has(key)) {
        entries.value.push(item);
        seen.add(key);
      }
    }
    total.value = page.total;
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  } finally {
    loadingMore.value = false;
  }
}

function jobName(entry: ExportHistoryItem): string {
  if (!entry.job_dir) return "已清理";
  const parts = entry.job_dir.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : entry.job_id;
}

function openSession(entry: ExportHistoryItem): void {
  ui.goDetail(entry.session_id);
}

function openReport(entry: ExportHistoryItem): void {
  ui.goDetail(entry.session_id, "p-report");
}

async function openDir(entry: ExportHistoryItem): Promise<void> {
  if (!entry.dir_exists || !entry.job_dir) {
    toast.show("目录已不存在", "warn");
    return;
  }
  try {
    await api.openLocalPath(entry.job_dir);
    toast.show("已打开产物目录");
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}

async function confirmClear(): Promise<void> {
  if (clearing.value) return;
  clearing.value = true;
  try {
    await api.clearExportHistory();
    entries.value = [];
    total.value = 0;
    clearOpen.value = false;
    toast.show("已清除导出历史");
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  } finally {
    clearing.value = false;
  }
}

onMounted(() => {
  void load();
});
</script>

<template>
  <div class="card set-card" data-testid="history-card">
    <div class="set-head">
      <TlIcon name="clock" />
      <h3>导出历史</h3>
      <span class="hist-note">仅记录在本机 · 保留最近 100 条</span>
      <TlButton
        v-if="entries.length > 0"
        variant="ghost"
        size="sm"
        data-testid="history-clear"
        :disabled="clearing || loading"
        @click="clearOpen = true"
      >
        清除历史记录
      </TlButton>
    </div>

    <div v-if="loading && entries.length === 0" class="hist-skeleton" data-testid="history-loading">
      <div class="sk-stack">
        <TlSkeleton width="100%" height="42px" radius="12px" />
        <TlSkeleton width="100%" height="42px" radius="12px" />
        <TlSkeleton width="100%" height="42px" radius="12px" />
      </div>
    </div>

    <div v-else-if="error" class="hist-error" data-testid="history-error">
      <div class="err-box">
        <TlIcon name="warn" />
        <div>
          <div>{{ error }}</div>
          <TlButton size="sm" variant="plain" style="margin-top: 8px" data-testid="history-retry" @click="load">
            重试
          </TlButton>
        </div>
      </div>
    </div>

    <div v-else-if="entries.length === 0" data-testid="history-empty">
      <TlEmpty title="还没有导出记录" desc="完成一次导出后会出现在这里">
        <TlButton variant="tint" size="sm" data-testid="history-go-export" @click="ui.navigate('wizard')">
          去导出向导
        </TlButton>
      </TlEmpty>
    </div>

    <template v-else>
      <div class="hist-scroll">
        <div class="hist-table">
          <div class="t-head hist-grid">
            <span>时间</span><span>会话</span><span>档位</span><span>结果</span><span>产物目录</span><span>操作</span>
          </div>
          <div
            v-for="entry in entries"
            :key="`${entry.job_id}:${entry.time}`"
            class="hist-row hist-grid"
            data-testid="history-row"
            :data-job-id="entry.job_id"
            :data-status="entry.status"
          >
            <span class="hist-time">{{ formatDateTime(entry.time) }}</span>
            <span class="hist-session">
              <button
                type="button"
                class="hist-title"
                data-testid="history-title"
                :title="`查看会话：${entry.session_title}`"
                @click="openSession(entry)"
              >
                {{ entry.session_title }}
              </button>
              <span v-if="entry.status === 'failed' && entry.error" class="hist-err" :title="entry.error">
                {{ entry.error }}
              </span>
            </span>
            <span>
              <TlBadge :tone="entry.profile === 'internal' ? 'gray' : 'blue'">{{ entry.profile }}</TlBadge>
            </span>
            <span>
              <TlBadge
                :tone="entry.status === 'succeeded' ? 'green' : 'red'"
                :title="entry.error || undefined"
                data-testid="history-status"
              >
                {{ entry.status === "succeeded" ? "成功 PASS" : "失败" }}
              </TlBadge>
            </span>
            <span class="hist-dir mono" :title="entry.job_dir || '产物目录已清理'" data-testid="history-dir">
              {{ jobName(entry) }}
            </span>
            <span class="hist-ops">
              <button
                type="button"
                class="chip-btn"
                data-testid="history-open-dir"
                :disabled="!entry.dir_exists"
                :title="entry.dir_exists ? '打开产物目录' : '目录已不存在'"
                @click="openDir(entry)"
              >
                打开目录
              </button>
              <button
                type="button"
                class="chip-btn"
                data-testid="history-view-report"
                @click="openReport(entry)"
              >
                查看报告
              </button>
            </span>
          </div>
        </div>
      </div>
      <div v-if="entries.length < total" class="hist-foot">
        <TlButton
          variant="plain"
          size="sm"
          data-testid="history-more"
          :disabled="loadingMore"
          @click="loadMore"
        >
          {{ loadingMore ? "加载中…" : `显示更多（剩余 ${total - entries.length} 条）` }}
        </TlButton>
      </div>
    </template>

    <TlModal
      :open="clearOpen"
      title="清除导出历史"
      width="420px"
      @update:open="clearOpen = $event"
    >
      <p data-testid="history-clear-text">清除全部导出历史记录？不会删除已生成的产物目录。</p>
      <template #footer>
        <TlButton variant="plain" data-testid="history-clear-cancel" @click="clearOpen = false">取消</TlButton>
        <TlButton
          variant="primary"
          data-testid="history-clear-confirm"
          :disabled="clearing"
          @click="confirmClear"
        >
          确认清除
        </TlButton>
      </template>
    </TlModal>
  </div>
</template>
