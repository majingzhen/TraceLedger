<script setup lang="ts">
withDefaults(defineProps<{ pad?: boolean }>(), { pad: false });
</script>

<template>
  <div class="card" :class="{ pad }">
    <slot />
  </div>
</template>
