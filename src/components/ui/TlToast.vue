<script setup lang="ts">
// 底部居中毛玻璃胶囊 Toast；挂载在应用壳内。
import { computed } from "vue";
import TlIcon from "./TlIcon.vue";
import { useToast } from "./useToast";

const { state } = useToast();
const icon = computed(() => (state.tone === "warn" ? "warn" : "check"));
</script>

<template>
  <div class="toast" :class="{ show: state.visible }" role="status" aria-live="polite" data-testid="toast">
    <TlIcon :name="icon" />
    <span>{{ state.message }}</span>
  </div>
</template>
