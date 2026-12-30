<script setup lang="ts">
// 胶囊按钮：variant=primary|tint|plain|ghost；size=md|sm|lg；按下缩放、禁用降透明度。
import TlIcon from "./TlIcon.vue";

const props = withDefaults(
  defineProps<{
    variant?: "primary" | "tint" | "plain" | "ghost";
    size?: "md" | "sm" | "lg";
    disabled?: boolean;
    icon?: string;
    type?: "button" | "submit";
  }>(),
  { variant: "plain", size: "md", disabled: false, type: "button", icon: undefined },
);

const emit = defineEmits<{ (e: "click", ev: MouseEvent): void }>();

function onClick(ev: MouseEvent): void {
  if (props.disabled) return;
  emit("click", ev);
}
</script>

<template>
  <button
    :type="type"
    class="btn"
    :class="[`btn-${variant}`, size !== 'md' ? `btn-${size}` : '']"
    :disabled="disabled"
    @click="onClick"
  >
    <TlIcon v-if="icon" :name="icon" />
    <slot />
  </button>
</template>
