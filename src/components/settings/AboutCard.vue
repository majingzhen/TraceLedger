<script setup lang="ts">
// 关于卡：应用版本 / 规则集版本 / 词表哈希 / 数据与隐私（只读展示，无外链与更新检查）。
import type { AboutDto } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import TlBadge from "../ui/TlBadge.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";

const props = withDefaults(defineProps<{ about: AboutDto | null; loading?: boolean }>(), { loading: false });
</script>

<template>
  <div class="card set-card" data-testid="about-card">
    <div class="set-head">
      <TlIcon name="doc" />
      <h3>关于</h3>
    </div>

    <template v-if="props.loading && !props.about">
      <div class="about-row"><span class="k">应用版本</span><TlSkeleton width="120px" height="12px" /></div>
      <div class="about-row"><span class="k">规则集版本</span><TlSkeleton width="120px" height="12px" /></div>
      <div class="about-row"><span class="k">词表哈希</span><TlSkeleton width="120px" height="12px" /></div>
    </template>

    <template v-else>
      <div class="about-row">
        <span class="k">应用版本</span>
        <span class="v" data-testid="about-version">
          {{ props.about ? `${props.about.product_name} ${props.about.app_version}` : "—" }}
        </span>
        <TlBadge tone="green">MVP</TlBadge>
      </div>
      <div class="about-row">
        <span class="k">规则集版本</span>
        <span class="v" data-testid="about-ruleset">
          {{ props.about ? `ruleset ${props.about.ruleset_version.startsWith("v") ? props.about.ruleset_version : `v${props.about.ruleset_version}`}` : "—" }}
        </span>
      </div>
      <div class="about-row">
        <span class="k">词表哈希</span>
        <span class="v mono" :title="props.about?.lexicon_hash || undefined" data-testid="about-hash">
          {{ props.about?.lexicon_hash_short || "—" }}
        </span>
      </div>
      <div class="about-row">
        <span class="k">数据与隐私</span>
        <span class="v privacy-v" data-testid="about-privacy">
          {{ props.about?.offline_note || "无账号 · 无云同步 · 无遥测 · 默认本地处理，使用外部模型前按次确认。" }}
        </span>
      </div>
    </template>
  </div>
</template>
