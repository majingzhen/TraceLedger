<script setup lang="ts">
// 工具调用卡：工具名胶囊 + 状态徽标（成功/失败/未返回）+ 时长 + 参数 JSON 着色（>20 行折叠）+ 结果块。
import { computed, ref } from "vue";
import type { ToolNode } from "../../utils/timeline";
import { toolStatus } from "../../utils/timeline";
import { highlightJson, prettyJsonValue, type JsonLine } from "../../utils/jsonHighlight";
import TlBadge from "../ui/TlBadge.vue";
import ToolResultBlock from "./ToolResultBlock.vue";

const props = defineProps<{ node: ToolNode }>();

const ARG_LIMIT = 20;

const status = computed(() => toolStatus(props.node.result));
const statusTone = computed(() => (status.value === "failed" ? "red" : status.value === "success" ? "green" : "gray"));
const statusLabel = computed(() =>
  status.value === "failed" ? "失败" : status.value === "success" ? "成功" : "未返回",
);
const toolName = computed(() => (props.node.call.tool_name ?? "").trim() || "未知工具");

const durationText = computed(() => {
  const ms = props.node.call.duration_ms;
  if (ms === null || ms === undefined) return "";
  if (ms < 1000) return `${ms} ms`;
  return `${(ms / 1000).toFixed(1)} s`;
});

const argsEmpty = computed(() => {
  const a = props.node.call.args;
  if (a === undefined || a === null) return true;
  if (typeof a === "string") return a.trim() === "";
  if (Array.isArray(a)) return a.length === 0;
  if (typeof a === "object") return Object.keys(a as Record<string, unknown>).length === 0;
  return false;
});

const argsLines = computed<JsonLine[]>(() => {
  if (argsEmpty.value) return [];
  return highlightJson(props.node.call.args);
});

const argsOpen = ref(true);
const argsExpanded = ref(false);

const shownArgs = computed<JsonLine[]>(() => {
  if (argsExpanded.value || argsLines.value.length <= ARG_LIMIT) return argsLines.value;
  return argsLines.value.slice(0, ARG_LIMIT);
});
const argsTruncated = computed(() => !argsExpanded.value && argsLines.value.length > ARG_LIMIT);

const emptyNote = computed(() => {
  const a = props.node.call.args;
  if (typeof a === "string" && a.trim() !== "") return prettyJsonValue(a);
  return "";
});
</script>

<template>
  <div class="toolcard" :class="{ err: status === 'failed' }">
    <div class="tool-head">
      <span class="tool-name">{{ toolName }}</span>
      <span v-if="durationText" class="ms">{{ durationText }}</span>
      <button
        v-if="!argsEmpty"
        type="button"
        class="chip-btn"
        style="margin-left: auto"
        @click="argsOpen = !argsOpen"
      >
        {{ argsOpen ? "收起参数" : "展开参数" }}
      </button>
      <TlBadge :tone="statusTone" :dot="true">{{ statusLabel }}</TlBadge>
    </div>

    <template v-if="!argsEmpty">
      <template v-if="argsOpen">
        <pre class="code"><div v-for="(line, i) in shownArgs" :key="i" class="code-line"><span v-for="(tok, j) in line.tokens" :key="j" :class="tok.cls">{{ tok.text }}</span></div></pre>
        <div v-if="argsTruncated" class="result-more">
          <button type="button" class="expand-btn" @click="argsExpanded = true">
            展开全部（共 {{ argsLines.length }} 行）
          </button>
        </div>
      </template>
    </template>
    <template v-else>
      <div v-if="emptyNote" class="code" style="padding: 8px 12px">{{ emptyNote }}</div>
      <div v-else class="tool-section-label">无参数</div>
    </template>

    <ToolResultBlock v-if="node.result" :result="node.result" />
  </div>
</template>
