<script setup lang="ts">
// 工具统计 Tab：按工具聚合调用次数、失败次数、最近调用时间。
import { computed } from "vue";
import type { Step } from "../../api/types";
import TlEmpty from "../ui/TlEmpty.vue";
import { formatClock } from "../../utils/format";
import { summarizeTools } from "../../utils/toolStats";

const props = defineProps<{ steps: Step[] }>();
const stats = computed(() => summarizeTools(props.steps));
</script>

<template>
  <div class="panel on" id="p-tools" data-testid="panel-tools">
    <div v-if="stats.length === 0" class="panel-card">
      <TlEmpty title="本会话没有工具调用" desc="本会话的步骤中没有 tool_call 事件。" />
    </div>
    <div v-else class="panel-card">
      <div class="ph pg">
        <span>工具</span><span>调用次数</span><span>失败</span><span>最近调用</span>
      </div>
      <div v-for="stat in stats" :key="stat.tool_name" class="prow pg" data-testid="tool-stat-row">
        <span><span class="tool-name">{{ stat.tool_name }}</span></span>
        <span class="dim">{{ stat.calls }}</span>
        <span class="dim" :class="{ fail: stat.failures > 0 }">{{ stat.failures }}</span>
        <span class="dim">{{ stat.last_ts ? formatClock(stat.last_ts) : "—" }}</span>
      </div>
    </div>
  </div>
</template>
