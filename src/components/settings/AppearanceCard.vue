<script setup lang="ts">
// 设置页「外观」卡：跟随系统 / 浅色 / 深色 三态，持久化到 config.json。
import { computed } from "vue";
import { THEME_LABELS, useUiStore } from "../../stores/ui";
import type { ThemeSetting } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import TlSegmented from "../ui/TlSegmented.vue";
import { useToast } from "../ui/useToast";

const ui = useUiStore();
const toast = useToast();

const ORDER: ThemeSetting[] = ["system", "light", "dark"];

const options = computed(() =>
  ORDER.map((v) => ({
    value: v,
    label: THEME_LABELS[v],
    title: v === "system" ? "跟随系统外观自动切换" : undefined,
  })),
);

function onPick(value: string): void {
  const next = value as ThemeSetting;
  if (next === ui.preference) return;
  ui.setTheme(next);
  toast.show(`外观：${THEME_LABELS[next]}`);
}
</script>

<template>
  <div class="card set-card" data-testid="theme-card">
    <div class="set-head">
      <TlIcon :name="ui.effectiveTheme === 'dark' ? 'moon' : 'sun'" />
      <h3>外观</h3>
      <span>保存到 config.json，重启后保持</span>
    </div>
    <div class="set-row">
      <div class="lab">
        <div class="t">主题</div>
        <div class="d">跟随系统时，随操作系统浅色 / 深色外观自动切换</div>
      </div>
      <div class="set-ctrl">
        <TlSegmented
          :model-value="ui.preference"
          :options="options"
          aria-label="外观"
          test-id="set-theme"
          @update:model-value="onPick"
        />
      </div>
    </div>
  </div>
</template>
