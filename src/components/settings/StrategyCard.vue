<script setup lang="ts">
// 导出策略卡：大文件阈值 / 二进制策略 / Git 时间窗步进器 / 默认档位；改动即抛给父级保存。
import { computed } from "vue";
import type { AppSettings, BigFileThreshold, BinaryPolicy, Profile } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import TlSegmented from "../ui/TlSegmented.vue";

const props = withDefaults(
  defineProps<{
    settings: AppSettings;
    disabled?: boolean;
  }>(),
  { disabled: false },
);

const emit = defineEmits<{
  (e: "change", patch: Partial<AppSettings>): void;
}>();

const THRESHOLD_OPTIONS: Array<{ value: BigFileThreshold; label: string }> = [
  { value: "2MB", label: "2 MB" },
  { value: "10MB", label: "10 MB" },
  { value: "unlimited", label: "不限制" },
];
const BINARY_OPTIONS: Array<{ value: BinaryPolicy; label: string }> = [
  { value: "metadata_only", label: "仅元数据 + 哈希" },
  { value: "truncate_hash", label: "截断头尾 + 哈希" },
];
const PROFILE_OPTIONS: Array<{ value: Profile; label: string }> = [
  { value: "annotation", label: "annotation" },
  { value: "internal", label: "internal" },
];

const padding = computed(() => {
  const n = Number(props.settings.git_padding_minutes ?? 0);
  if (Number.isNaN(n)) return 0;
  return Math.min(30, Math.max(0, Math.trunc(n)));
});

function onThreshold(value: string): void {
  if (props.disabled || value === props.settings.big_file_threshold) return;
  emit("change", { big_file_threshold: value as BigFileThreshold });
}

function onBinary(value: string): void {
  if (props.disabled || value === props.settings.binary_policy) return;
  emit("change", { binary_policy: value as BinaryPolicy });
}

function onProfile(value: string): void {
  if (props.disabled || value === props.settings.default_profile) return;
  emit("change", { default_profile: value as Profile });
}

function stepPadding(delta: number): void {
  if (props.disabled) return;
  const next = Math.min(30, Math.max(0, padding.value + delta));
  if (next === padding.value) return;
  emit("change", { git_padding_minutes: next });
}
</script>

<template>
  <div class="card set-card" data-testid="strategy-card">
    <div class="set-head">
      <TlIcon name="sliders" />
      <h3>导出策略</h3>
      <span>影响后续导出，不追溯已生成的包</span>
    </div>

    <div class="set-row">
      <div class="lab">
        <div class="t">大文件阈值</div>
        <div class="d">超过阈值的文件不附原文，仅截断头尾或记录哈希</div>
      </div>
      <div class="set-ctrl">
        <TlSegmented
          :model-value="props.settings.big_file_threshold"
          :options="THRESHOLD_OPTIONS"
          aria-label="大文件阈值"
          test-id="set-threshold"
          @update:model-value="onThreshold"
        />
      </div>
    </div>

    <div class="set-row">
      <div class="lab">
        <div class="t">二进制文件</div>
        <div class="d">图片、音视频等默认仅保留元数据与哈希</div>
      </div>
      <div class="set-ctrl">
        <TlSegmented
          :model-value="props.settings.binary_policy"
          :options="BINARY_OPTIONS"
          aria-label="二进制文件策略"
          test-id="set-binary"
          @update:model-value="onBinary"
        />
      </div>
    </div>

    <div class="set-row">
      <div class="lab">
        <div class="t">Git 关联时间窗</div>
        <div class="d">在会话时间窗前后各扩展的分钟数，用于匹配 commits</div>
      </div>
      <div class="set-ctrl">
        <div class="stepper" role="group" aria-label="Git 关联时间窗">
          <button
            type="button"
            data-testid="git-pad-minus"
            aria-label="减少时间窗"
            :disabled="props.disabled || padding <= 0"
            @click="stepPadding(-1)"
          >
            −
          </button>
          <span class="v" data-testid="git-pad-value">±{{ padding }} 分钟</span>
          <button
            type="button"
            data-testid="git-pad-plus"
            aria-label="增加时间窗"
            :disabled="props.disabled || padding >= 30"
            @click="stepPadding(1)"
          >
            +
          </button>
        </div>
      </div>
    </div>

    <div class="set-row">
      <div class="lab">
        <div class="t">默认导出档位</div>
        <div class="d">进入导出向导时的初始档位；切到 internal 仍需显式确认</div>
      </div>
      <div class="set-ctrl">
        <TlSegmented
          :model-value="props.settings.default_profile"
          :options="PROFILE_OPTIONS"
          aria-label="默认导出档位"
          test-id="set-profile"
          @update:model-value="onProfile"
        />
      </div>
    </div>
  </div>
</template>
