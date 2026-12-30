<script setup lang="ts">
// 步骤 3：确认词表与规则版本（四格键值 + 最近修改/校验状态 + 编辑词表入口）。
import { computed } from "vue";
import type { Profile, RulesetSummaryDto } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import TlButton from "../ui/TlButton.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import { shortHash4 } from "../../utils/format";

const props = withDefaults(
  defineProps<{
    profile: Profile;
    ruleset: RulesetSummaryDto | null;
    loading?: boolean;
    error?: string | null;
  }>(),
  { loading: false, error: null },
);
const emit = defineEmits<{ (e: "edit-lexicon"): void; (e: "view-rules"): void; (e: "retry"): void }>();

const version = computed(() => {
  const v = props.ruleset?.ruleset_version ?? "";
  if (!v) return "—";
  return v.startsWith("v") ? v : `v${v}`;
});
const hashShort = computed(() => {
  const r = props.ruleset;
  if (!r) return "—";
  if (r.lexicon_hash_short) return r.lexicon_hash_short;
  return shortHash4(r.lexicon_hash);
});
const valid = computed(() => props.ruleset?.lexicon_valid !== false);
</script>

<template>
  <div class="wiz-panel on" data-testid="wiz-panel-lexicon">
    <div class="wiz-h">确认词表与规则版本</div>
    <p class="wiz-d">导出会记录当前规则版本与词表哈希，保证同一输入、同一规则下结果可复现。</p>

    <div v-if="props.loading && !props.ruleset" class="kv-grid">
      <div v-for="i in 4" :key="i" class="kv">
        <TlSkeleton width="52%" height="11px" />
        <div style="margin-top: 8px"><TlSkeleton width="76%" height="17px" /></div>
      </div>
    </div>

    <div v-else-if="props.error && !props.ruleset" class="err-box" style="margin-top: 15px">
      <TlIcon name="warn" />
      <div>
        <div>{{ props.error }}</div>
        <TlButton size="sm" variant="plain" style="margin-top: 8px" @click="emit('retry')">重试</TlButton>
      </div>
    </div>

    <template v-else>
      <div class="kv-grid" data-testid="lexicon-kv">
        <div class="kv">
          <div class="lab">导出档位</div>
          <div class="val" data-testid="lex-profile">{{ props.profile }}</div>
        </div>
        <div class="kv">
          <div class="lab">规则集版本</div>
          <div class="val" data-testid="lex-version">{{ version }}</div>
        </div>
        <div class="kv">
          <div class="lab">词表哈希</div>
          <div class="val mono" :title="props.ruleset?.lexicon_hash" data-testid="lex-hash">{{ hashShort }}</div>
        </div>
        <div class="kv">
          <div class="lab">词表条目</div>
          <div class="val" data-testid="lex-entries">
            {{ props.ruleset?.lexicon_entries ?? 0 }}<small>启用 {{ props.ruleset?.lexicon_enabled ?? 0 }}</small>
          </div>
        </div>
      </div>

      <div class="wiz-note" data-testid="lex-status">
        <TlIcon :name="valid ? 'doc' : 'warn'" :style="valid ? '' : 'color:var(--red-ink)'" />
        <span v-if="valid">
          <b>最近修改</b>　{{ props.ruleset?.lexicon_mtime || "—" }} · 词表校验通过，可用于导出。
        </span>
        <span v-else style="color: var(--red-ink)">
          <b>词表校验未通过</b>　{{ props.ruleset?.lexicon_error || "词表文件格式非法，请修正后再继续。" }}
        </span>
      </div>

      <div class="wiz-btns">
        <TlButton variant="plain" icon="rules" data-testid="editLexBtn" @click="emit('edit-lexicon')">编辑词表</TlButton>
        <TlButton variant="ghost" data-testid="step-lex-view-rules" @click="emit('view-rules')">查看内置规则</TlButton>
      </div>
    </template>
  </div>
</template>
