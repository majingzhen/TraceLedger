<script setup lang="ts">
// 骨架占位块。
withDefaults(defineProps<{ width?: string; height?: string; radius?: string }>(), {
  width: "100%",
  height: "14px",
  radius: "8px",
});
</script>

<template>
  <div class="skeleton" :style="{ width, height, borderRadius: radius }" aria-hidden="true" />
</template>
