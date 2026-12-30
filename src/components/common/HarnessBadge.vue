<script setup lang="ts">
import { computed } from "vue";
import { harnessClass, harnessLabel, harnessMark } from "../../utils/format";

const props = defineProps<{ harness?: string | null }>();
const cls = computed(() => harnessClass(props.harness));
const label = computed(() => harnessLabel(props.harness));
const mark = computed(() => harnessMark(props.harness));
</script>

<template>
  <span class="harness" :class="cls"><span class="mark">{{ mark }}</span>{{ label }}</span>
</template>
