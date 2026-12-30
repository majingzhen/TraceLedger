<script setup lang="ts">
// 导入校验失败弹窗：逐条列出 `第 {index+1} 条 · {field} · {message}`，不修改当前词表与磁盘。
import type { ValidationIssueDto } from "../../api/types";
import TlModal from "../ui/TlModal.vue";
import TlButton from "../ui/TlButton.vue";

const props = withDefaults(
  defineProps<{
    open: boolean;
    errors: ValidationIssueDto[];
    message?: string | null;
  }>(),
  { message: null },
);

const emit = defineEmits<{ (e: "update:open", value: boolean): void }>();

function location(issue: ValidationIssueDto): string {
  return issue.index !== null && issue.index !== undefined ? `第 ${issue.index + 1} 条` : "整体";
}
</script>

<template>
  <TlModal
    :open="props.open"
    title="导入失败：词表校验未通过"
    width="560px"
    @update:open="emit('update:open', $event)"
  >
    <p class="imp-err-intro" data-testid="import-errors-intro">
      导入的文件未通过校验，当前词表与磁盘文件均未做任何修改。请修正后重新导入。
    </p>
    <p v-if="props.message" class="imp-err-msg">{{ props.message }}</p>
    <ul v-if="props.errors.length" class="imp-err-list">
      <li v-for="(issue, index) in props.errors" :key="index" data-testid="import-error-item">
        {{ location(issue) }} · {{ issue.field }} · {{ issue.message }}
      </li>
    </ul>
    <template #footer>
      <TlButton variant="plain" data-testid="import-errors-close" @click="emit('update:open', false)">关闭</TlButton>
    </template>
  </TlModal>
</template>
