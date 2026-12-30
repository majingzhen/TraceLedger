<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from "vue";
import { fileNameOf } from "../../utils/format";
import type { SessionProject } from "../../utils/sessionProjects";
import TlIcon from "../ui/TlIcon.vue";

defineOptions({ inheritAttrs: false });
const props = defineProps<{ projects: SessionProject[] }>();
const model = defineModel<string | null>({ required: true });
const id = useId();
const trigger = ref<HTMLButtonElement>();
const popup = ref<HTMLElement>();
const search = ref<HTMLInputElement>();
const open = ref(false);
const query = ref("");
const active = ref(0);
const position = ref<Record<string, string>>({});
const current = computed(() => props.projects.find((p) => p.key === model.value));
const label = computed(() => {
  if (model.value === null) return "全部项目";
  return current.value?.name ?? (fileNameOf(model.value) || "未分组");
});
const options = computed(() => {
  const q = query.value.trim().replace(/\\/g, "/").toLowerCase();
  if (q) return props.projects.filter((p) => p.name.toLowerCase().includes(q) || p.path.toLowerCase().includes(q));
  const count = props.projects.reduce((total, p) => total + p.count, 0);
  return [{ key: null, name: "全部项目", path: "", count }, ...props.projects];
});

function place(): void {
  if (!trigger.value) return;
  const bounds = trigger.value.getBoundingClientRect();
  const width = Math.min(368, window.innerWidth - 24);
  const left = bounds.left + width < window.innerWidth - 12 ? bounds.left : bounds.right - width;
  const below = window.innerHeight - bounds.bottom - 18;
  const above = bounds.top - 18;
  const up = below < 290 && above > below;
  position.value = {
    width: width + "px",
    left: Math.max(12, Math.min(left, window.innerWidth - width - 12)) + "px",
    maxHeight: Math.min(392, up ? above : below) + "px",
    [up ? "bottom" : "top"]: (up ? window.innerHeight - bounds.top + 6 : bounds.bottom + 6) + "px",
  };
}

function highlight(index: number): void {
  active.value = Math.max(0, Math.min(index, options.value.length - 1));
  void nextTick(() => {
    document.getElementById(id + '-' + active.value)?.scrollIntoView?.({ block: "nearest" });
  });
}

function show(): void {
  query.value = "";
  place();
  open.value = true;
  highlight(options.value.findIndex((p) => p.key === model.value));
  void nextTick(() => search.value?.focus({ preventScroll: true }));
}

function close(): void {
  open.value = false;
  trigger.value?.focus({ preventScroll: true });
}

function select(index: number): void {
  const item = options.value[index];
  if (!item) return;
  model.value = item.key;
  close();
}

function outside(event: Event): void {
  const node = event.target as Node;
  if (!trigger.value?.contains(node) && !popup.value?.contains(node)) open.value = false;
}

function detach(): void {
  document.removeEventListener("pointerdown", outside);
  document.removeEventListener("focusin", outside);
  window.removeEventListener("scroll", place, true);
  window.removeEventListener("resize", place);
}

watch(open, (visible) => {
  if (!visible) return detach();
  document.addEventListener("pointerdown", outside);
  document.addEventListener("focusin", outside);
  window.addEventListener("scroll", place, true);
  window.addEventListener("resize", place);
});
watch(query, () => highlight(0));
onBeforeUnmount(detach);
</script>

<template>
  <button
    ref="trigger"
    v-bind="$attrs"
    type="button"
    class="project-picker"
    :title="current?.path || label"
    :aria-label="'筛选项目，' + label"
    :aria-expanded="open"
    :aria-controls="open ? id : undefined"
    aria-haspopup="listbox"
    @click="open ? close() : show()"
    @keydown.down.prevent="show"
  >
    <TlIcon name="folder" />
    <span>{{ label }}</span>
    <TlIcon name="chev-d" />
  </button>
  <Teleport to="body">
    <div v-if="open" ref="popup" class="project-popup" :style="position" @keydown.esc.stop.prevent="close">
      <div class="search">
        <TlIcon name="search" />
        <input
          ref="search"
          v-model="query"
          type="search"
          role="combobox"
          aria-label="搜索项目名称或路径"
          placeholder="搜索项目名称或路径"
          autocomplete="off"
          aria-expanded="true"
          :aria-controls="id"
          :aria-activedescendant="options.length ? id + '-' + active : undefined"
          @keydown.down.prevent="highlight(active + 1)"
          @keydown.up.prevent="highlight(active - 1)"
          @keydown.enter.prevent="!$event.isComposing && select(active)"
          @keydown.tab="close"
        />
      </div>
      <div :id="id" class="project-options" role="listbox" aria-label="项目">
        <div
          v-for="(project, index) in options"
          :id="id + '-' + index"
          :key="project.key ?? id"
          role="option"
          :aria-selected="project.key === model"
          :class="{ active: active === index }"
          :title="project.path || project.name"
          @mouseenter="active = index"
          @mousedown.prevent
          @click="select(index)"
        >
          <div class="project-details">
            <strong>{{ project.name }}</strong>
            <span v-if="project.path">{{ project.path }}</span>
          </div>
          <span class="project-count">{{ project.count }}</span>
          <TlIcon v-if="project.key === model" name="check" />
        </div>
        <div v-if="!options.length" class="pick-empty">没有匹配的项目</div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.project-popup {
  position: fixed; z-index: 50; display: flex; flex-direction: column; gap: 6px; padding: 8px;
  background: var(--bg-card); box-shadow: var(--shadow-float), 0 0 0 1px var(--line-strong); border-radius: 14px;
}
.project-popup .search { flex: none; max-width: none; }
.project-options { overflow-y: auto; overscroll-behavior: contain; scrollbar-width: thin; }
[role="option"] {
  display: grid; grid-template-columns: minmax(0, 1fr) auto 16px; align-items: center;
  gap: 12px; padding: 8px 10px; border-radius: 8px; cursor: pointer;
}
[role="option"].active { background: var(--bg-hover); }
[aria-selected="true"] { color: var(--accent); }
[aria-selected="true"].active { background: var(--accent-soft); }
.project-details > * { display: block; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.project-details strong { font-size: 13px; font-weight: 570; }
.project-details span { font: 11.5px/1.6 var(--font-mono); color: var(--ink-2); }
.project-count { font-size: 12px; color: var(--ink-2); font-variant-numeric: tabular-nums; }
.project-options .ic { width: 15px; height: 15px; }
</style>
