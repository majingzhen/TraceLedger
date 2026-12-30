<script setup lang="ts">
// 空态：标题 + 说明 + 操作插槽；沿用原型 .empty 样式。
defineProps<{ title: string; desc?: string }>();
</script>

<template>
  <div class="empty">
    <div class="big">{{ title }}</div>
    <div v-if="desc">{{ desc }}</div>
    <slot />
  </div>
</template>
