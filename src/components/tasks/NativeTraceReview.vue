<script setup lang="ts">
import { ref, watch } from "vue";
import { openLocalPath } from "../../api";
import { toApiError, type CaptureDiff, type NativeTrace } from "../../api/types";
import { formatBytes } from "../../utils/format";
import TlButton from "../ui/TlButton.vue";

const props = defineProps<{
  trace: NativeTrace; diff: CaptureDiff; workspace: string; reviewing: boolean; disabled: boolean;
}>();
const emit = defineEmits<{ confirm: [] }>();
const kinds = { added: "新增", modified: "修改", deleted: "删除" };
const reviewed = ref(false);
const error = ref("");
watch(() => props.trace, () => { reviewed.value = false; });

async function open(directory: string) {
  error.value = "";
  try {
    await openLocalPath(directory);
  } catch (raw) {
    error.value = toApiError(raw).message;
  }
}
</script>

<template>
  <details :open="reviewing" class="trace">
    <summary>原生 JSONL 与工作区变更 · 只读</summary>
    <p class="wiz-d">{{ trace.name }}　{{ trace.size }} 字节</p>
    <p class="wiz-d">会话 {{ trace.session_id }}　记录模型 {{ trace.model }}</p>
    <p class="wiz-d">SHA-256 <span class="mono">{{ trace.sha256 }}</span></p>
    <p v-for="warning in trace.warnings" :key="warning" class="callout">{{ warning }}</p>
    <p class="wiz-d">请逐行检查所有轮次、工具内容和路径。发现敏感信息或无关对话时，处理输入和环境后重新采集。</p>
    <pre class="code" data-testid="native-content" aria-label="完整原生 JSONL" tabindex="0">{{ trace.content }}</pre>
    <div class="sec-head">
      <h3 class="sec-title">变更清单 · {{ diff.changes.length }} 项</h3>
      <div class="wiz-actions">
        <TlButton size="sm" icon="folder" data-testid="capture-baseline" @click="open(workspace.replace(/work$/, 'before'))">查看冻结输入</TlButton>
        <TlButton size="sm" icon="folder" data-testid="capture-work" @click="open(workspace)">打开工作副本</TlButton>
      </div>
    </div>
    <p v-if="error" class="callout err" role="alert">{{ error }}</p>
    <p v-for="warning in diff.warnings" :key="warning" class="callout">{{ warning }}</p>
    <ul>
      <li v-for="file in diff.changes" :key="file.path">
        {{ kinds[file.kind] }}　{{ file.path }}　{{ formatBytes(file.size) }}
        <p v-if="file.sha256" class="wiz-d mono">SHA-256 {{ file.sha256 }}</p>
      </li>
    </ul>
    <details v-if="diff.patch">
      <summary>完整 Git 补丁</summary>
      <p class="wiz-d">如需脱敏，请处理输入后重新采集，并复核补丁的可应用性。</p>
      <pre class="code" tabindex="0">{{ diff.patch }}</pre>
    </details>
    <p v-else class="wiz-d">{{ diff.git ? '未生成可重放补丁' : '普通文件夹，按最终文件交付' }}</p>
    <div v-if="reviewing" class="wiz-foot">
      <label><input v-model="reviewed" type="checkbox" data-testid="native-reviewed" :disabled="disabled" />已核对完整原件、模型与文件变更，仅含本项任务</label>
      <TlButton variant="primary" data-testid="capture-confirm" :disabled="!reviewed || disabled" @click="emit('confirm')">确认复核并预览</TlButton>
    </div>
  </details>
</template>

<style scoped>
.trace { margin-top: 14px; }
summary { cursor: pointer; font-weight: 600; color: var(--accent); }
.code { margin-top: 8px; max-height: 320px; overflow: auto; white-space: pre-wrap; }
.sec-head { margin-top: 16px; flex-wrap: wrap; }
ul { list-style: none; padding: 0; margin: 8px 0; max-height: 240px; overflow: auto; }
li { padding: 8px 0; border-top: 1px solid var(--line); }
label { font-size: 13px; }
input { accent-color: var(--accent); margin-right: 6px; vertical-align: middle; }
</style>
