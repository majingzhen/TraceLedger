<script setup lang="ts">
import { computed } from "vue";
import TlBadge from "../ui/TlBadge.vue";
import { statusLabel, statusTone } from "../../utils/format";

const props = defineProps<{ status?: string | null; error?: string | null; dot?: boolean }>();
const tone = computed(() => statusTone(props.status));
const label = computed(() => statusLabel(props.status));
const title = computed(() => {
  if (props.status === "failed") return props.error || "解析失败";
  if (props.status === "archived") return "无法结构化解析，仅保留归档文件";
  return undefined;
});
</script>

<template>
  <TlBadge :tone="tone" :dot="dot" :title="title">{{ label }}</TlBadge>
</template>
