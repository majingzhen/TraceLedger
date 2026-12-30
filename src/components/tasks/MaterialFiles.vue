<script setup lang="ts">
import { computed } from "vue";
import type { MaterialRole } from "../../api/types";
import { ROLE_NAMES, useTasksStore, validFileName } from "../../stores/tasks";
import { formatBytes } from "../../utils/format";
import TlButton from "../ui/TlButton.vue";

const props = defineProps<{ role: MaterialRole }>();
const store = useTasksStore();
const name = computed(() => ROLE_NAMES[props.role]);
const files = computed(() => store.draft.uses.filter((use) => {
  if (use.role !== props.role) return false;
  return use.role !== "answer" || !store.outputs.some((out) => out.version_id === use.version_id);
}));
</script>

<template>
  <section :aria-label="name" class="materials">
    <div class="sec-head">
      <h3 class="sec-title">{{ role === 'answer' ? '另传修正版' : name }}</h3>
      <TlButton variant="tint" size="sm" icon="plus" :data-testid="'task-' + role" @click="store.pick(role)">
        {{ role === 'answer' ? '添加修正版' : '添加' + name }}
      </TlButton>
    </div>
    <p v-if="!files.length && role !== 'answer'" class="wiz-d">
      {{ role === 'input' ? '添加收到的原始资料' : '添加实际完成的文件' }}
    </p>
    <div v-for="(file, i) in files" :key="file.version_id" class="material">
      <label class="field-label">
        出包名
        <input
          v-model="file.file_name" class="input" :aria-label="name + '出包名 ' + (i + 1)"
          :aria-invalid="!validFileName(file.file_name)" :class="{ invalid: !validFileName(file.file_name) }"
        />
      </label>
      <div v-if="!validFileName(file.file_name)" class="field-err">请填写有效文件名，去掉路径符号和末尾的空格或句点。</div>
      <p class="wiz-d">来源 {{ store.versions.get(file.version_id)?.source_path }}</p>
      <div class="material-actions">
        <span>{{ formatBytes(store.versions.get(file.version_id)?.size) }}</span>
        <TlButton variant="ghost" size="sm" :data-testid="'task-replace-' + role" @click="store.pick(role, file.version_id)">更换</TlButton>
        <TlButton variant="ghost" size="sm" :data-testid="'task-remove-' + role" @click="store.remove(file.version_id, role)">移除</TlButton>
      </div>
    </div>
  </section>
</template>

<style scoped>
.materials { min-width: 0; }
.material { border-top: 1px solid var(--line); padding-top: 8px; overflow-wrap: anywhere; }
.material .input { margin-top: 4px; font-weight: 400; }
.material-actions { display: flex; align-items: center; margin: 4px 0; color: var(--ink-2); font-size: 12px; }
.material-actions > span { margin-right: auto; }
</style>
