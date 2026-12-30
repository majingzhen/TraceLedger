<script setup lang="ts">
// 模态框：焦点陷阱、Esc 关闭、关闭后归还焦点。
import { nextTick, onBeforeUnmount, ref, watch } from "vue";

const props = withDefaults(defineProps<{ open: boolean; title: string; width?: string }>(), {
  width: "440px",
});
const emit = defineEmits<{ (e: "update:open", value: boolean): void; (e: "close"): void }>();

const dialogRef = ref<HTMLElement | null>(null);
let previousFocus: HTMLElement | null = null;

const FOCUSABLE =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusables(): HTMLElement[] {
  const root = dialogRef.value;
  if (!root) return [];
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE));
}

function close(): void {
  emit("update:open", false);
  emit("close");
}

function onKeydown(ev: KeyboardEvent): void {
  if (ev.key === "Escape") {
    ev.preventDefault();
    ev.stopPropagation();
    close();
    return;
  }
  if (ev.key !== "Tab") return;
  const items = focusables();
  if (items.length === 0) {
    ev.preventDefault();
    dialogRef.value?.focus();
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement as HTMLElement | null;
  if (ev.shiftKey) {
    if (active === first || !dialogRef.value?.contains(active)) {
      ev.preventDefault();
      last.focus();
    }
  } else if (active === last) {
    ev.preventDefault();
    first.focus();
  }
}

function restoreFocus(): void {
  const target = previousFocus;
  previousFocus = null;
  if (target && typeof target.focus === "function" && document.contains(target)) {
    target.focus();
  }
}

watch(
  () => props.open,
  (isOpen, wasOpen) => {
    if (isOpen) {
      previousFocus = (document.activeElement as HTMLElement | null) ?? null;
      void nextTick(() => {
        const items = focusables();
        if (items.length > 0) items[0].focus();
        else dialogRef.value?.focus();
      });
    } else if (wasOpen) {
      restoreFocus();
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  if (props.open) restoreFocus();
});
</script>

<template>
  <div v-if="open" class="modal-backdrop" @click.self="close">
    <div
      ref="dialogRef"
      class="modal"
      role="dialog"
      aria-modal="true"
      :aria-label="title"
      :style="{ width }"
      tabindex="-1"
      @keydown="onKeydown"
    >
      <h3 class="modal-title">{{ title }}</h3>
      <div class="modal-body"><slot /></div>
      <div class="modal-foot"><slot name="footer" /></div>
    </div>
  </div>
</template>
