<script setup lang="ts">
// 分段控件：v-model 绑定选中值；可选计数与 tabs 样式；方向键 / Home / End 键盘切换。
import { nextTick, ref } from "vue";
interface SegOption {
  value: string;
  label: string;
  count?: number;
  title?: string;
}

const props = withDefaults(
  defineProps<{
    modelValue: string;
    options: SegOption[];
    tabs?: boolean;
    ariaLabel?: string;
    testId?: string;
  }>(),
  { tabs: false, ariaLabel: undefined, testId: undefined },
);

const emit = defineEmits<{ (e: "update:modelValue", value: string): void }>();

const rootRef = ref<HTMLElement | null>(null);

function select(value: string): void {
  if (value !== props.modelValue) emit("update:modelValue", value);
}

function tabIndexFor(value: string, index: number): number {
  if (props.options.some((o) => o.value === props.modelValue)) {
    return value === props.modelValue ? 0 : -1;
  }
  return index === 0 ? 0 : -1;
}

function focusValue(value: string): void {
  void nextTick(() => {
    const buttons = rootRef.value?.querySelectorAll<HTMLElement>("button[data-value]");
    if (!buttons) return;
    for (const btn of Array.from(buttons)) {
      if (btn.dataset.value === value) {
        btn.focus();
        return;
      }
    }
  });
}

function onKeydown(ev: KeyboardEvent): void {
  const opts = props.options;
  if (opts.length === 0) return;
  let index = opts.findIndex((o) => o.value === props.modelValue);
  if (index < 0) index = 0;
  let next = index;
  switch (ev.key) {
    case "ArrowRight":
    case "ArrowDown":
      next = (index + 1) % opts.length;
      break;
    case "ArrowLeft":
    case "ArrowUp":
      next = (index - 1 + opts.length) % opts.length;
      break;
    case "Home":
      next = 0;
      break;
    case "End":
      next = opts.length - 1;
      break;
    default:
      return;
  }
  ev.preventDefault();
  const target = opts[next];
  if (target.value !== props.modelValue) emit("update:modelValue", target.value);
  focusValue(target.value);
}
</script>

<template>
  <div
    ref="rootRef"
    class="seg"
    :class="{ tabs }"
    role="tablist"
    aria-orientation="horizontal"
    :aria-label="ariaLabel"
    :data-testid="testId"
    @keydown="onKeydown"
  >
    <button
      v-for="(opt, index) in options"
      :key="opt.value"
      type="button"
      role="tab"
      :aria-selected="opt.value === modelValue"
      :tabindex="tabIndexFor(opt.value, index)"
      :class="{ on: opt.value === modelValue }"
      :data-value="opt.value"
      :title="opt.title"
      @click="select(opt.value)"
    >
      <slot name="option" :option="opt">{{ opt.label }}</slot>
      <span v-if="opt.count !== undefined" class="n">{{ opt.count }}</span>
    </button>
  </div>
</template>
