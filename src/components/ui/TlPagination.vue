<script setup lang="ts">
import { computed } from "vue";
import TlIcon from "./TlIcon.vue";

const props = defineProps<{
  total: number;
  page: number;
  pageSize: number;
  sizes: number[];
}>();
const emit = defineEmits<{
  "update:page": [page: number];
  "update:pageSize": [size: number];
}>();

const pageCount = computed(() => Math.ceil(props.total / props.pageSize));
const first = computed(() => (props.page - 1) * props.pageSize + 1);
const last = computed(() => Math.min(props.total, props.page * props.pageSize));

// 总页数再多，也只显示首尾和当前页附近的页码。
const buttons = computed(() => {
  const end = pageCount.value;
  if (end <= 7) return Array.from({ length: end }, (_, i) => i + 1);
  if (props.page <= 4) return [1, 2, 3, 4, 5, null, end];
  if (props.page >= end - 3) return [1, null, end - 4, end - 3, end - 2, end - 1, end];
  return [1, null, props.page - 1, props.page, props.page + 1, null, end];
});

function changeSize(event: Event): void {
  emit("update:pageSize", Number((event.target as HTMLSelectElement).value));
}
</script>

<template>
  <nav v-if="total > sizes[0]" class="pager">
    <span class="pager-range" aria-live="polite">{{ first }}–{{ last }} / 共 {{ total }} 条</span>
    <label class="pager-size">
      <select :value="pageSize" aria-label="每页条数" @change="changeSize">
        <option v-for="size in sizes" :key="size" :value="size">{{ size }} 条/页</option>
      </select>
      <TlIcon name="chev-d" />
    </label>
    <div class="pager-pages">
      <button type="button" aria-label="上一页" :disabled="page <= 1" @click="emit('update:page', page - 1)">
        <TlIcon name="chev-l" />
      </button>
      <template v-for="(n, index) in buttons" :key="index">
        <span v-if="n == null" aria-hidden="true">…</span>
        <button
          v-else
          type="button"
          :aria-label="`第 ${n} 页`"
          :aria-current="page === n ? 'page' : undefined"
          @click="emit('update:page', n)"
        >{{ n }}</button>
      </template>
      <button type="button" aria-label="下一页" :disabled="page >= pageCount" @click="emit('update:page', page + 1)">
        <TlIcon name="chev-r" />
      </button>
    </div>
  </nav>
</template>
