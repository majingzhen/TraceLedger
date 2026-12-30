<script setup lang="ts">
// 业务词表表格：类型/内容/标签/启用开关/删除；保存失败的行按 index 标红并显示校验原因。
import type { LexiconEntry, ValidationIssueDto } from "../../api/types";
import TlBadge from "../ui/TlBadge.vue";
import TlSwitch from "../ui/TlSwitch.vue";
import TlIcon from "../ui/TlIcon.vue";

const props = withDefaults(
  defineProps<{
    entries: LexiconEntry[];
    issues?: ValidationIssueDto[];
    disabled?: boolean;
  }>(),
  { issues: () => [], disabled: false },
);

const emit = defineEmits<{
  (e: "toggle", index: number, value: boolean): void;
  (e: "delete", index: number): void;
}>();

function rowIssue(index: number): ValidationIssueDto | null {
  return props.issues.find((i) => i.index === index) ?? null;
}

function errorText(issue: ValidationIssueDto): string {
  const prefix =
    issue.code === "invalid_regex"
      ? "正则非法："
      : issue.code === "empty_content"
        ? "内容不能为空："
        : issue.code === "duplicate_entry"
          ? "词条重复："
          : "校验失败：";
  return `${prefix}${issue.message}`;
}

function labelTone(label: LexiconEntry["label"]): "violet" | "teal" | "orange" {
  if (label === "EMP_ID") return "teal";
  if (label === "INTERNAL") return "orange";
  return "violet";
}
</script>

<template>
  <div class="lex-scroll">
    <div class="lex-table">
      <div class="t-head lg">
        <span>类型</span><span>内容</span><span>标签</span><span>启用</span><span></span>
      </div>
      <div v-if="props.entries.length === 0" class="lex-empty" data-testid="lex-empty">
        词表为空。点击「新增条目」或「导入 YAML」添加需要脱敏的业务词条。
      </div>
      <div
        v-for="(entry, index) in props.entries"
        :key="`${index}:${entry.type}:${entry.content}`"
        class="lrow-wrap"
        :class="{ invalid: !!rowIssue(index) }"
        data-testid="lex-row"
        :data-index="index"
      >
        <div class="lrow lg">
          <span>
            <TlBadge :tone="entry.type === 'regex' ? 'teal' : 'blue'">
              {{ entry.type === "regex" ? "正则" : "精确" }}
            </TlBadge>
          </span>
          <span class="content" :title="entry.content">
            <code v-if="entry.type === 'regex'">{{ entry.content }}</code>
            <template v-else>{{ entry.content }}</template>
          </span>
          <span><TlBadge :tone="labelTone(entry.label)" class="tag">{{ entry.label }}</TlBadge></span>
          <span>
            <TlSwitch
              :model-value="entry.enabled"
              :disabled="props.disabled"
              :data-testid="`lex-switch-${index}`"
              :aria-label="`启用 ${entry.content}`"
              @update:model-value="emit('toggle', index, $event)"
            />
          </span>
          <span>
            <button
              type="button"
              class="icon-btn lex-del"
              :disabled="props.disabled"
              :data-testid="`lex-del-${index}`"
              :aria-label="`删除 ${entry.content}`"
              @click="emit('delete', index)"
            >
              <TlIcon name="trash" />
            </button>
          </span>
        </div>
        <div
          v-if="rowIssue(index)"
          class="lex-row-err"
          data-testid="lex-row-error"
          :title="errorText(rowIssue(index)!)"
        >
          {{ errorText(rowIssue(index)!) }}
        </div>
      </div>
    </div>
  </div>
</template>
