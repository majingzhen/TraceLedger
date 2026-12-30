<script setup lang="ts">
// 步骤 5 完成/失败/取消态：单结果页、多结果列表、失败命中摘要与重试入口。
import { computed } from "vue";
import type { ExportBatchResult, ExportJobResult } from "../../api/types";
import * as api from "../../api";
import { toApiError } from "../../api/types";
import TlButton from "../ui/TlButton.vue";
import TlIcon from "../ui/TlIcon.vue";
import TlBadge from "../ui/TlBadge.vue";
import ReportSummary from "../report/ReportSummary.vue";
import { useToast } from "../ui/useToast";
import { approxSize, formatElapsed } from "../../utils/format";

const props = defineProps<{ result: ExportBatchResult }>();
const emit = defineEmits<{
  (e: "view-report", sessionId: string): void;
  (e: "retry", jobId: string): void;
  (e: "retry-all"): void;
  (e: "back-preflight"): void;
  (e: "adjust-lexicon"): void;
  (e: "continue"): void;
}>();
const toast = useToast();

const jobs = computed(() => props.result.jobs);
const single = computed(() => jobs.value.length === 1);
const job = computed(() => jobs.value[0]);
const successCount = computed(() => jobs.value.filter((j) => j.status === "succeeded").length);
const failCount = computed(() => jobs.value.filter((j) => j.status === "failed").length);
const cancelCount = computed(() => jobs.value.filter((j) => j.status === "cancelled").length);
const allCancelled = computed(
  () => jobs.value.length > 0 && jobs.value.every((j) => j.status === "cancelled"),
);
const anyFailed = computed(() => failCount.value > 0);
const singleSucceeded = computed(() => single.value && job.value.status === "succeeded");
const singleFailed = computed(() => single.value && job.value.status === "failed");

const STAGE_NAMES: Record<string, string> = {
  validate: "校验",
  align: "对齐文件",
  redact: "脱敏",
  pack: "打包",
  rescan: "整包复扫",
};

const failureHeading = computed(() => {
  const err = job.value?.error;
  if (!err) return "整包复扫未通过，产物已清理";
  if (err.stage === "rescan") return err.message || "整包复扫未通过，产物已清理";
  const stageName = STAGE_NAMES[err.stage] || err.stage;
  return `${stageName}失败：${err.message || "未知错误"}`;
});

const multiSummary = computed(() => {
  const parts = [`${successCount.value} 成功`];
  if (failCount.value > 0) parts.push(`${failCount.value} 失败`);
  if (cancelCount.value > 0) parts.push(`${cancelCount.value} 已取消`);
  return `${jobs.value.length} 个会话导出完成 · ${parts.join(" · ")}`;
});

function titleOf(j: ExportJobResult): string {
  return j.session_title || j.session_id;
}

function errorText(j: ExportJobResult): string {
  const err = j.error;
  if (!err) return "";
  if (err.stage === "rescan") return err.message || "整包复扫未通过，产物已清理";
  return `${STAGE_NAMES[err.stage] || err.stage}失败：${err.message || "未知错误"}`;
}

const CAT_LABELS: Array<[keyof NonNullable<ExportJobResult["report_summary"]>["summary"]["categories"], string]> = [
  ["pii", "PII"],
  ["credential", "凭证"],
  ["path_identity", "路径身份"],
  ["network", "网络"],
  ["business", "业务"],
  ["custom", "自定义"],
];

function hitSummary(j: ExportJobResult): string {
  const report = j.report_summary;
  if (!report) return "";
  const c = report.summary.categories;
  return `${CAT_LABELS.map(([k, label]) => `${label} ${c[k]}`).join(" · ")}（共 ${report.summary.total_hits} 次）`;
}

async function openDir(j: ExportJobResult): Promise<void> {
  if (!j.job_dir) return;
  try {
    await api.openLocalPath(j.job_dir);
    toast.show("已打开产物目录");
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}
</script>

<template>
  <div class="wiz-panel on" data-testid="wiz-panel-result">
    <!-- 全部取消 -->
    <div v-if="allCancelled" class="exp-done" data-testid="result-cancelled">
      <div class="pass-ring big pending"><TlIcon name="clock" /></div>
      <h2>已取消导出，未留下任何产物</h2>
      <p>当前批次已中止并清理临时目录，历史记录不会新增。</p>
      <div class="exp-btns">
        <TlButton variant="primary" icon="refresh" data-testid="result-restart" @click="emit('retry-all')">重新导出</TlButton>
        <TlButton variant="plain" data-testid="result-back-preflight" @click="emit('back-preflight')">返回预检</TlButton>
      </div>
    </div>

    <!-- 单会话成功 -->
    <div v-else-if="singleSucceeded" class="exp-done" data-testid="result-success">
      <div class="pass-ring big"><TlIcon name="check" /></div>
      <h2>导出完成，整包复扫 PASS</h2>
      <p>产物只写入本地目录，manifest 已记录规则版本与词表哈希。</p>
      <div class="exp-path" :title="job.job_dir || ''">
        <TlIcon name="folder" />{{ job.job_dir || job.job_name || job.job_id }}
      </div>
      <div class="exp-stats" data-testid="result-stats">
        <div class="st">
          <div class="n">{{ job.stats.files_written }}</div>
          <div class="l">写入文件</div>
        </div>
        <div class="st">
          <div class="n">{{ job.stats.total_hits }}</div>
          <div class="l">脱敏命中</div>
        </div>
        <div class="st">
          <div class="n">{{ approxSize(job.stats.package_bytes) }}</div>
          <div class="l">产物体积</div>
        </div>
        <div class="st">
          <div class="n">{{ formatElapsed(job.stats.elapsed_ms) }}</div>
          <div class="l">用时</div>
        </div>
      </div>
      <div class="exp-btns">
        <TlButton variant="primary" icon="folder" data-testid="openOutBtn" @click="openDir(job)">打开目录</TlButton>
        <TlButton variant="plain" icon="doc" data-testid="result-view-report" @click="emit('view-report', job.session_id)">
          查看报告
        </TlButton>
        <TlButton variant="ghost" data-testid="result-continue" @click="emit('continue')">继续导出</TlButton>
      </div>
    </div>

    <!-- 单会话失败 -->
    <div v-else-if="singleFailed" class="exp-done" data-testid="result-failed">
      <div class="pass-ring big fail"><TlIcon name="warn" /></div>
      <h2>{{ failureHeading }}</h2>
      <p>本次导出判定失败，临时产物已全部清理，未留下任何文件。</p>
      <div class="exp-btns">
        <TlButton variant="primary" icon="refresh" data-testid="result-retry" @click="emit('retry', job.job_id)">
          重试
        </TlButton>
        <TlButton variant="plain" icon="rules" data-testid="result-adjust-lex" @click="emit('adjust-lexicon')">
          调整词表
        </TlButton>
        <TlButton variant="plain" data-testid="result-back-preflight" @click="emit('back-preflight')">返回预检</TlButton>
      </div>
      <div v-if="job.report_summary" style="margin-top: 18px; text-align: left" data-testid="failed-report-summary">
        <ReportSummary :report="job.report_summary" :time="props.result.started_at" />
      </div>
    </div>

    <!-- 多会话结果 -->
    <div v-else class="exp-done" data-testid="result-multi">
      <div
        class="pass-ring big"
        :class="anyFailed && successCount === 0 ? 'fail' : ''"
      >
        <TlIcon :name="anyFailed && successCount === 0 ? 'warn' : 'check'" />
      </div>
      <h2>{{ multiSummary }}</h2>
      <p>成功会话的产物已写入本地目录；失败会话已清理临时文件。</p>

      <div class="job-list" data-testid="result-jobs">
        <div v-for="j in jobs" :key="j.job_id" class="job-card" data-testid="result-job-card" :data-status="j.status">
          <div class="job-main">
            <div class="job-title" :title="titleOf(j)">{{ titleOf(j) }}</div>
            <div class="job-sub">{{ j.job_name || j.job_id }}</div>
            <div v-if="j.status === 'failed'" class="job-err">{{ errorText(j) }}</div>
            <div v-if="j.status === 'failed' && j.report_summary" class="job-hits">
              命中摘要：{{ hitSummary(j) }}
            </div>
            <div v-if="j.status === 'succeeded'" class="job-sub" style="margin-top: 4px">
              {{ j.stats.files_written }} 个文件 · {{ j.stats.total_hits }} 次命中 ·
              {{ approxSize(j.stats.package_bytes) }} · {{ formatElapsed(j.stats.elapsed_ms) }}
            </div>
          </div>
          <div class="job-ops">
            <TlBadge v-if="j.status === 'succeeded'" tone="green" dot>PASS</TlBadge>
            <TlBadge v-else-if="j.status === 'failed'" tone="red" dot>FAIL</TlBadge>
            <TlBadge v-else tone="gray">已取消</TlBadge>
            <button
              v-if="j.status === 'succeeded' && j.job_dir"
              type="button"
              class="chip-btn"
              data-testid="job-open-dir"
              @click="openDir(j)"
            >
              打开目录
            </button>
            <button
              v-if="j.status === 'succeeded'"
              type="button"
              class="chip-btn"
              data-testid="job-view-report"
              @click="emit('view-report', j.session_id)"
            >
              查看报告
            </button>
            <button
              v-if="j.status === 'failed'"
              type="button"
              class="chip-btn"
              data-testid="job-retry"
              @click="emit('retry', j.job_id)"
            >
              重试
            </button>
          </div>
        </div>
      </div>

      <div class="exp-btns">
        <template v-if="anyFailed">
          <TlButton variant="primary" icon="refresh" data-testid="result-retry" @click="emit('retry-all')">
            重试失败项
          </TlButton>
          <TlButton variant="plain" icon="rules" data-testid="result-adjust-lex" @click="emit('adjust-lexicon')">
            调整词表
          </TlButton>
          <TlButton variant="plain" data-testid="result-back-preflight" @click="emit('back-preflight')">返回预检</TlButton>
        </template>
        <TlButton variant="ghost" data-testid="result-continue" @click="emit('continue')">继续导出</TlButton>
      </div>
    </div>
  </div>
</template>
