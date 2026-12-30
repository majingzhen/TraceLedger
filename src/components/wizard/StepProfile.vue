<script setup lang="ts">
// 步骤 2：选择脱敏档位（radio 语义，方向键切换）；internal 选中时显示橙色警示条。
import type { Profile } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";

const props = defineProps<{ profile: Profile }>();
const emit = defineEmits<{ (e: "select", profile: Profile): void }>();

function choose(next: Profile): void {
  if (next === props.profile) return;
  emit("select", next);
}

function onKeydown(ev: KeyboardEvent): void {
  if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(ev.key)) return;
  ev.preventDefault();
  choose(props.profile === "annotation" ? "internal" : "annotation");
}
</script>

<template>
  <div class="wiz-panel on" data-testid="wiz-panel-profile">
    <div class="wiz-h">选择脱敏档位</div>
    <p class="wiz-d">档位决定脱敏强度与可交付对象。对外交付只允许 annotation。</p>

    <div class="profile-grid" role="radiogroup" aria-label="脱敏档位" @keydown="onKeydown">
      <button
        type="button"
        class="profile"
        :class="{ on: props.profile === 'annotation' }"
        role="radio"
        :aria-checked="props.profile === 'annotation'"
        :tabindex="props.profile === 'annotation' ? 0 : -1"
        data-testid="profile-annotation"
        @click="choose('annotation')"
      >
        <div class="pf-top">
          <span class="appicon sm tone-blue"><TlIcon name="globe" /></span>
          <div><span class="pf-name">对外标注 / 训练</span><span class="pf-en">annotation</span></div>
          <span class="pf-flag static">默认档位</span>
          <span class="radio"></span>
        </div>
        <div class="pf-desc">对外交付 · 全链路强制脱敏 · 二进制不附原文</div>
        <ul class="pf-list">
          <li><TlIcon name="check" />整包复扫必须 PASS，失败即清理产物</li>
          <li><TlIcon name="check" />二进制仅保留元数据与 SHA-256</li>
          <li><TlIcon name="check" />manifest 不携带可回溯原主人的标识</li>
        </ul>
      </button>

      <button
        type="button"
        class="profile"
        :class="{ on: props.profile === 'internal' }"
        role="radio"
        :aria-checked="props.profile === 'internal'"
        :tabindex="props.profile === 'internal' ? 0 : -1"
        data-testid="profile-internal"
        @click="choose('internal')"
      >
        <div class="pf-top">
          <span class="appicon sm tone-gray"><TlIcon name="lock" /></span>
          <div><span class="pf-name">仅本人复盘</span><span class="pf-en">internal</span></div>
          <span class="pf-flag static gray">受限</span>
          <span class="radio"></span>
        </div>
        <div class="pf-desc">仅本人复盘 · 仍去密钥与强 PII</div>
        <ul class="pf-list">
          <li><TlIcon name="check" />保留相对路径结构与较多上下文</li>
          <li><TlIcon name="check" />仍移除密钥、手机号、邮箱等强敏感项</li>
          <li><TlIcon name="check" />不提供任何对外分享入口</li>
        </ul>
      </button>
    </div>

    <div v-show="props.profile === 'internal'" class="callout" data-testid="internalWarn" role="alert">
      <TlIcon name="warn" />
      <span>internal 档保留更多上下文，仅限本人复盘使用，请勿交付给他人。对外交付请切回 annotation。</span>
    </div>

    <div class="wiz-note">
      <TlIcon name="shield" />
      <span><b>强制净化管线</b>　解析 → 对齐 → RedactEngine → Packager → 复扫。界面里不存在任何跳过脱敏的导出路径。</span>
    </div>
  </div>
</template>
