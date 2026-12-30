<script setup lang="ts">
// 内置规则类别卡（只读）：图标与色调按类别 id 映射，内容全部来自 ruleset summary。
import { computed } from "vue";
import type { CategoryDto } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";

const props = defineProps<{ category: CategoryDto }>();

interface CategoryMeta {
  tone: "red" | "orange" | "teal" | "blue" | "violet" | "gray";
  icon: string;
}

const META: Record<string, CategoryMeta> = {
  pii: { tone: "red", icon: "user" },
  credential: { tone: "orange", icon: "lock" },
  path_identity: { tone: "teal", icon: "folder" },
  network: { tone: "blue", icon: "globe" },
  business: { tone: "violet", icon: "rules" },
  custom: { tone: "gray", icon: "sliders" },
};

const meta = computed<CategoryMeta>(() => META[props.category.id] ?? { tone: "gray", icon: "rules" });
</script>

<template>
  <div class="card rule-card" data-testid="rule-card" :data-category="props.category.id">
    <span class="appicon sm" :class="`tone-${meta.tone}`"><TlIcon :name="meta.icon" /></span>
    <div class="rule-main">
      <div class="rule-name">{{ props.category.name }} <code>{{ props.category.id }}</code></div>
      <div class="rule-items">{{ props.category.description }}</div>
      <div v-if="props.category.examples.length" class="rule-ex">
        <span v-for="ex in props.category.examples" :key="ex">{{ ex }}</span>
      </div>
    </div>
  </div>
</template>
