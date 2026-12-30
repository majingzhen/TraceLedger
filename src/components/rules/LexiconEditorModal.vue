<script setup lang="ts">
// 新增词条弹窗：类型（精确/正则）、内容、标签、启用；正则时实时提示 Rust regex 限制；
// 保存失败（后端结构化 issues）保持弹窗打开，在内容字段下标红显示后端 message。
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type { LexiconEntry, ValidationIssueDto } from "../../api/types";
import TlModal from "../ui/TlModal.vue";
import TlSegmented from "../ui/TlSegmented.vue";
import TlSwitch from "../ui/TlSwitch.vue";
import TlButton from "../ui/TlButton.vue";

const props = withDefaults(
  defineProps<{
    open: boolean;
    saving?: boolean;
    issue?: ValidationIssueDto | null;
  }>(),
  { saving: false, issue: null },
);

const emit = defineEmits<{
  (e: "update:open", value: boolean): void;
  (e: "submit", entry: LexiconEntry): void;
}>();

const TYPE_OPTIONS = [
  { value: "exact", label: "精确" },
  { value: "regex", label: "正则" },
];
const LABEL_OPTIONS = [
  { value: "CLIENT", label: "CLIENT" },
  { value: "PROJECT", label: "PROJECT" },
  { value: "EMP_ID", label: "EMP_ID" },
  { value: "INTERNAL", label: "INTERNAL" },
];

const type = ref<LexiconEntry["type"]>("exact");
const content = ref("");
const label = ref<LexiconEntry["label"]>("CLIENT");
const enabled = ref(true);

// 防抖：仅在停止输入 200ms 后更新「可能不被 Rust regex 支持」的警告样式
const suspicious = ref(false);
let hintTimer: ReturnType<typeof setTimeout> | null = null;

const REGEX_HINT = "正则为 Rust regex 语法，不支持 lookaround / 反向引用";

const isRegex = computed(() => type.value === "regex");
const canSubmit = computed(() => content.value.trim().length > 0 && !props.saving);
const contentError = computed(() => {
  const issue = props.issue;
  if (!issue) return null;
  if (issue.field && issue.field !== "content") return null;
  const prefix = issue.code === "invalid_regex" ? "正则非法：" : issue.code === "empty_content" ? "内容不能为空：" : "校验失败：";
  return `${prefix}${issue.message}`;
});
const otherError = computed(() => {
  const issue = props.issue;
  if (!issue || !issue.field || issue.field === "content") return null;
  return `校验失败（${issue.field}）：${issue.message}`;
});

function scheduleHintCheck(): void {
  if (hintTimer) clearTimeout(hintTimer);
  hintTimer = null;
  if (!isRegex.value) {
    suspicious.value = false;
    return;
  }
  hintTimer = setTimeout(() => {
    hintTimer = null;
    const text = content.value;
    suspicious.value = /\(\?[=!<]/.test(text) || /\\[1-9]/.test(text);
  }, 200);
}

function resetForm(): void {
  type.value = "exact";
  content.value = "";
  label.value = "CLIENT";
  enabled.value = true;
  suspicious.value = false;
  if (hintTimer) clearTimeout(hintTimer);
  hintTimer = null;
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) resetForm();
    else if (hintTimer) {
      clearTimeout(hintTimer);
      hintTimer = null;
    }
  },
  { immediate: true },
);

watch([type, content], () => scheduleHintCheck());

onBeforeUnmount(() => {
  if (hintTimer) clearTimeout(hintTimer);
  hintTimer = null;
});

function close(): void {
  emit("update:open", false);
}

function submit(): void {
  if (!canSubmit.value) return;
  emit("submit", {
    type: type.value,
    content: content.value.trim(),
    label: label.value,
    enabled: enabled.value,
  });
}
</script>

<template>
  <TlModal
    :open="props.open"
    title="新增词条"
    width="480px"
    @update:open="emit('update:open', $event)"
  >
    <form class="lex-form" data-testid="lex-editor" @submit.prevent="submit">
      <div class="field">
        <span class="field-label">类型</span>
        <TlSegmented
          v-model="type"
          :options="TYPE_OPTIONS"
          aria-label="词条类型"
          test-id="lex-type"
        />
      </div>

      <div class="field">
        <label class="field-label" for="lex-content-input">内容</label>
        <textarea
          id="lex-content-input"
          v-model="content"
          class="textarea"
          :class="{ invalid: !!contentError }"
          rows="2"
          placeholder="必填：精确文本，或 Rust regex 正则表达式"
          data-testid="lex-content"
          :aria-invalid="contentError ? 'true' : undefined"
        />
        <div v-if="isRegex" class="field-hint" :class="{ warn: suspicious }" data-testid="lex-regex-hint">
          {{ REGEX_HINT }}
        </div>
        <div v-if="contentError" class="field-err" data-testid="lex-content-error">
          {{ contentError }}
        </div>
      </div>

      <div class="field">
        <span class="field-label">标签</span>
        <TlSegmented
          v-model="label"
          :options="LABEL_OPTIONS"
          aria-label="词条标签"
          test-id="lex-label"
        />
      </div>

      <div class="field field-row">
        <span class="field-label">启用</span>
        <TlSwitch v-model="enabled" data-testid="lex-enabled" aria-label="启用该词条" />
        <span class="field-hint">关闭后该词条保留在词表中但不参与脱敏</span>
      </div>

      <div v-if="otherError" class="field-err">{{ otherError }}</div>
    </form>

    <template #footer>
      <TlButton variant="plain" data-testid="lex-cancel" @click="close">取消</TlButton>
      <TlButton
        variant="primary"
        data-testid="lex-submit"
        :disabled="!canSubmit"
        @click="submit"
      >
        {{ props.saving ? "保存中…" : "添加" }}
      </TlButton>
    </template>
  </TlModal>
</template>
