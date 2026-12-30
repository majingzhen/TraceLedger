<script setup lang="ts">
// 17px 圆角勾选框，支持半选（indeterminate）；点击事件阻止冒泡（行内不触发行跳转）。
import { onMounted, ref, watch } from "vue";

const props = withDefaults(
  defineProps<{
    modelValue?: boolean;
    indeterminate?: boolean;
    disabled?: boolean;
    ariaLabel?: string;
  }>(),
  { modelValue: false, indeterminate: false, disabled: false, ariaLabel: undefined },
);
const emit = defineEmits<{ (e: "update:modelValue", value: boolean): void }>();

const inputRef = ref<HTMLInputElement | null>(null);

function syncIndeterminate(): void {
  if (inputRef.value) inputRef.value.indeterminate = !!props.indeterminate;
}

onMounted(syncIndeterminate);
watch(() => props.indeterminate, syncIndeterminate);

function onChange(ev: Event): void {
  const checked = (ev.target as HTMLInputElement).checked;
  emit("update:modelValue", checked);
}
</script>

<template>
  <label class="cb" @click.stop>
    <input
      ref="inputRef"
      type="checkbox"
      :checked="modelValue"
      :disabled="disabled"
      :aria-label="ariaLabel"
      :aria-checked="indeterminate ? 'mixed' : modelValue"
      @change="onChange"
      @click.stop
    />
    <span />
  </label>
</template>
