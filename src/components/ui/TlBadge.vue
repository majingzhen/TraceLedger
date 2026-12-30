<script setup lang="ts">
// 徽标：高 22px，语义色 + 可选圆点。
withDefaults(
  defineProps<{
    tone?: "green" | "orange" | "red" | "blue" | "gray" | "violet" | "teal";
    dot?: boolean;
  }>(),
  { tone: "gray", dot: false },
);
</script>

<template>
  <span class="badge" :class="`b-${tone}`">
    <i v-if="dot" class="dot"></i>
    <slot />
  </span>
</template>
