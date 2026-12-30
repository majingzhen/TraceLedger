<script setup lang="ts">
// 详情右侧概览：会话概览 4 格、工具调用条形（前 6）、关联文件（前 5，点击跳文件 Tab）。
import { computed } from "vue";
import type { FileRef, RunIR } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import { formatDuration, fileNameOf, roleLabel } from "../../utils/format";
import { summarizeTools, summarizeToolTotals } from "../../utils/toolStats";
import { parseDate } from "../../utils/format";

const props = defineProps<{ run: RunIR; durationMs?: number | null; files?: FileRef[] }>();
const emit = defineEmits<{ (e: "go-files"): void }>();

const totals = computed(() => summarizeToolTotals(props.run.steps));
const duration = computed(() => {
  if (props.durationMs != null) return formatDuration(props.durationMs);
  const start = parseDate(props.run.started_at);
  const end = parseDate(props.run.ended_at);
  if (start && end) return formatDuration(end.getTime() - start.getTime());
  return "—";
});

const bars = computed(() => {
  const stats = summarizeTools(props.run.steps).slice(0, 6);
  const max = stats.length > 0 ? Math.max(...stats.map((s) => s.calls), 1) : 1;
  return stats.map((s) => ({ ...s, width: Math.max(6, Math.round((s.calls / max) * 100)) }));
});

const files = computed(() => (props.files ?? props.run.files).slice(0, 5));

function roleAction(role: string): string {
  if (role === "output") return "修改";
  if (role === "input") return "读取";
  if (role === "attachment") return "附件";
  return roleLabel(role);
}
</script>

<template>
  <aside class="inspector" data-testid="inspector">
    <div class="insp-card">
      <div class="insp-title">会话概览</div>
      <div class="mini-grid">
        <div class="mini-stat">
          <div class="n">{{ props.run.steps.length }}</div>
          <div class="l">步骤</div>
        </div>
        <div class="mini-stat">
          <div class="n">{{ totals.calls }}</div>
          <div class="l">工具调用</div>
        </div>
        <div class="mini-stat">
          <div class="n" :style="totals.failures > 0 ? 'color:var(--red-ink)' : ''">{{ totals.failures }}</div>
          <div class="l">失败调用</div>
        </div>
        <div class="mini-stat">
          <div class="n">{{ duration }}</div>
          <div class="l">总时长</div>
        </div>
      </div>
    </div>

    <div class="insp-card">
      <div class="insp-title">工具调用<span>共 {{ totals.calls }} 次</span></div>
      <template v-if="bars.length > 0">
        <div v-for="bar in bars" :key="bar.tool_name" class="bar-row">
          <span class="nm" :title="bar.tool_name">{{ bar.tool_name }}</span>
          <span class="track"><i class="fill" :style="{ width: bar.width + '%' }"></i></span>
          <span class="ct">{{ bar.calls }}</span>
        </div>
      </template>
      <div v-else class="tool-section-label">本会话没有工具调用</div>
    </div>

    <div class="insp-card">
      <div class="insp-title">关联文件<span>{{ (props.files ?? props.run.files).length }} 个</span></div>
      <template v-if="files.length > 0">
        <button
          v-for="file in files"
          :key="file.path"
          type="button"
          class="file-mini"
          :title="file.path"
          @click="emit('go-files')"
        >
          <TlIcon name="file" />
          <span>{{ fileNameOf(file.path) }}</span>
          <em>{{ roleAction(file.role) }}</em>
        </button>
      </template>
      <div v-else class="tool-section-label">本会话未关联文件</div>
    </div>
  </aside>
</template>
