<script setup lang="ts">
import { computed } from "vue";
import { reviewAiDraft } from "../../api";
import type { ModelDraft } from "../../api/types";
import { useTasksStore } from "../../stores/tasks";
import TlButton from "../ui/TlButton.vue";

const props = defineProps<{ draft: ModelDraft; index: number }>();
const store = useTasksStore();
const text = computed({
  get: () => store.draft.pending_edits?.[props.index] ?? props.draft.text,
  set(value: string) {
    store.draft.pending_edits ??= {};
    store.draft.pending_edits[props.index] = value;
  },
});
const labels: Record<string, string> = {
  title: "任务名称", instruction: "任务说明", approach: "做法", answer_text: "文字答案", checklist: "核对项",
};
const manual = computed(() => store.task?.manual_fields?.includes(props.draft.field));
const target = computed(() => labels[props.draft.field] ?? props.draft.field);
const blocked = computed(() => store.busy || store.conflict);
function review(action: "confirm" | "discard") {
  if (blocked.value) return;
  return store.change((task) => reviewAiDraft(task, props.index, action, text.value));
}
</script>

<template>
  <details class="ai-review" :open="!draft.confirmed">
    <summary>{{ target }} · {{ draft.confirmed ? '已核对' : 'AI 推测，待你核对' }}</summary>
    <p>{{ draft.model }} · 来源 {{ draft.source_labels?.join('、') || draft.segment_ids.join('、') }}</p>
    <p v-if="draft.evidence">依据　{{ draft.evidence }}</p>
    <p v-if="draft.original">人工原文　{{ draft.original }}</p>
    <p v-if="draft.confirmed" class="final">{{ draft.text }}</p>
    <template v-else>
      <textarea v-model="text" class="textarea" data-testid="ai-text" rows="3" :aria-label="'待核对的' + target" :disabled="manual || blocked" />
      <p v-if="manual" class="notice">此字段已设为纯人工，请在原字段中填写。</p>
      <p v-else-if="draft.field === 'title' && draft.source_links?.length" class="notice">
        确认后更新标题，当前任务只保留候选引用的 {{ draft.source_links.length }} 个历史步骤。
      </p>
      <div class="actions">
        <TlButton size="sm" data-testid="ai-discard" :disabled="blocked" @click="review('discard')">丢弃建议</TlButton>
        <TlButton size="sm" variant="tint" data-testid="ai-confirm" :disabled="blocked || manual || !text.trim()" @click="review('confirm')">
          确认并写入{{ target }}
        </TlButton>
      </div>
    </template>
  </details>
</template>

<style scoped>
.ai-review { border-top: 1px solid var(--line); margin-top: 14px; padding-top: 12px; }
summary { color: var(--accent); cursor: pointer; font-weight: 600; }
p { color: var(--ink-2); white-space: pre-wrap; margin-top: 8px; }
.final { color: var(--ink); }
.notice { color: var(--orange-ink); }
.textarea { font: inherit; margin-top: 8px; }
.actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; margin-top: 8px; }
</style>
