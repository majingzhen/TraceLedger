<script setup lang="ts">
// 报告摘要（结果页与详情报告 Tab 共用）：复扫环、六类命中卡、启发项提示；不渲染任何原文。
import { computed } from "vue";
import type { RedactReport } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import TlButton from "../ui/TlButton.vue";
import { formatDateTime, shortHash4 } from "../../utils/format";

const props = withDefaults(
  defineProps<{
    report: RedactReport;
    showJsonButton?: boolean;
    jsonDisabled?: boolean;
    jsonDisabledReason?: string;
    time?: string | null;
  }>(),
  { showJsonButton: false, jsonDisabled: false, jsonDisabledReason: undefined, time: null },
);
const emit = defineEmits<{ (e: "view-json"): void }>();

const CATS = [
  { key: "pii", label: "PII" },
  { key: "credential", label: "凭证 Credential" },
  { key: "path_identity", label: "路径身份" },
  { key: "network", label: "网络 Network" },
  { key: "business", label: "业务敏感词" },
  { key: "custom", label: "自定义 Custom" },
] as const;

const status = computed(() => props.report.rescan?.status ?? "pending");
const isPass = computed(() => status.value === "PASS");
const isFail = computed(() => status.value === "FAIL");
const ringClass = computed(() => (isPass.value ? "" : isFail.value ? "fail" : "pending"));
const ringIcon = computed(() => (isPass.value ? "check" : isFail.value ? "warn" : "clock"));
const title = computed(() =>
  isPass.value ? "复扫通过 · PASS" : isFail.value ? "复扫未通过 · FAIL" : "复扫状态待定",
);
const version = computed(() => `v${String(props.report.ruleset_version ?? "").replace(/^v/i, "")}`);
const metaTime = computed(() => formatDateTime(props.time ?? props.report.generated_at));

const cards = computed(() =>
  CATS.map((c) => {
    const count = props.report.summary?.categories?.[c.key] ?? 0;
    const seen = new Set<string>();
    const samples = props.report.samples ?? [];
    for (const s of samples) {
      if (s.category !== c.key) continue;
      if (s.placeholder) seen.add(s.placeholder);
      if (seen.size >= 3) break;
    }
    const examples = seen.size > 0 ? Array.from(seen).join(" ") : count > 0 ? "—" : "无命中";
    return { ...c, count, examples };
  }),
);

const heuristics = computed(() => props.report.heuristics ?? []);

const heuristicSummary = computed(() => {
  const counts = new Map<string, number>();
  for (const h of heuristics.value) {
    counts.set(h.kind, (counts.get(h.kind) ?? 0) + 1);
  }
  const parts: string[] = [];
  for (const [kind, n] of counts.entries()) {
    if (kind === "long_base64") parts.push(`检测到 ${n} 处超长 base64 片段`);
    else if (kind === "suspected_secret") parts.push(`检测到 ${n} 处疑似密钥串`);
    else parts.push(`检测到 ${n} 处 ${kind}`);
  }
  return `启发项 ${heuristics.value.length} 条：${parts.join("，")}，未命中任何规则，建议人工复核后再对外交付。`;
});
</script>

<template>
  <div class="report-summary" data-testid="report-summary">
    <div class="card report-hero">
      <div class="pass-ring" :class="ringClass"><TlIcon :name="ringIcon" /></div>
      <div>
        <h3 data-testid="report-title">{{ title }}</h3>
        <p>
          ruleset {{ version }} · 词表哈希 {{ shortHash4(props.report.lexicon_hash) }} · 档位
          {{ props.report.profile }} · {{ metaTime }}
        </p>
      </div>
      <TlButton
        v-if="showJsonButton"
        variant="plain"
        icon="doc"
        data-testid="report-json-btn"
        :disabled="jsonDisabled"
        :title="jsonDisabled ? jsonDisabledReason : undefined"
        @click="emit('view-json')"
      >
        查看 JSON 原件
      </TlButton>
    </div>

    <div class="hit-grid">
      <div v-for="card in cards" :key="card.key" class="hit" data-testid="report-hit-card">
        <div class="lab">{{ card.label }}</div>
        <div class="num">{{ card.count }}<small>次</small></div>
        <span class="ex" :title="card.examples">{{ card.examples }}</span>
      </div>
    </div>

    <div v-if="heuristics.length > 0" class="callout static" data-testid="report-heuristics">
      <TlIcon name="warn" />
      <div>
        <span>{{ heuristicSummary }}</span>
        <details class="heur-details" style="margin-top: 4px">
          <summary style="cursor: pointer; font-size: 12px; font-weight: 600">查看位置（{{ heuristics.length }} 条）</summary>
          <ul class="heur-list">
            <li v-for="(h, i) in heuristics" :key="i">{{ h.location }} · {{ h.length }} 字符</li>
          </ul>
        </details>
      </div>
    </div>
    <div v-else class="callout ok static" data-testid="report-heuristics-empty">
      <TlIcon name="shield" />
      <span>未发现需复核项</span>
    </div>
  </div>
</template>
