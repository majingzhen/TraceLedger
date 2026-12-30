<script setup lang="ts">
// 导出向导：5 步编排、hash 同步、预检调度、internal 确认弹窗与导出事件订阅。
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import * as api from "../api";
import { toApiError, type PreflightDto, type Profile, type RulesetSummaryDto, type SessionEntry } from "../api/types";
import { useAppStore } from "../stores/app";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import TlButton from "../components/ui/TlButton.vue";
import TlIcon from "../components/ui/TlIcon.vue";
import TlModal from "../components/ui/TlModal.vue";
import { useToast } from "../components/ui/useToast";
import Stepper from "../components/wizard/Stepper.vue";
import StepPick from "../components/wizard/StepPick.vue";
import StepProfile from "../components/wizard/StepProfile.vue";
import StepLexicon from "../components/wizard/StepLexicon.vue";
import StepPreflight from "../components/wizard/StepPreflight.vue";
import StepRunning from "../components/wizard/StepRunning.vue";
import StepResult from "../components/wizard/StepResult.vue";
import { approxSize } from "../utils/format";

const app = useAppStore();
const ui = useUiStore();
const wizard = useWizardStore();
const toast = useToast();

const sessions = ref<SessionEntry[]>([]);
const sessionsLoading = ref(false);
const ruleset = ref<RulesetSummaryDto | null>(null);
const rulesetLoading = ref(false);
const rulesetError = ref<string | null>(null);
const preflight = ref<PreflightDto | null>(null);
const preflightLoading = ref(false);
const preflightError = ref<string | null>(null);
const confirmOpen = ref(false);
const confirmSource = ref<"switch" | "next">("switch");
const hashReady = ref(false);

let offExport: (() => void) | null = null;
let pollTimer: ReturnType<typeof setInterval> | null = null;
let preToken = 0;
let listToken = 0;

const hint = computed(() => {
  switch (wizard.step) {
    case 1:
      return wizard.selectedCount === 0
        ? "至少选择 1 个会话"
        : `已选 ${wizard.selectedCount} 个会话，将各自产出独立的 job 目录`;
    case 2:
      return wizard.profile === "internal" && !wizard.internalConfirmed
        ? "internal 档仅限本人复盘，点击下一步后需先确认"
        : "档位决定脱敏强度与可交付对象；对外交付只允许 annotation";
    case 3:
      if (rulesetError.value && !ruleset.value) return rulesetError.value;
      if (!ruleset.value) return "正在读取词表状态…";
      if (ruleset.value.lexicon_valid === false) {
        return ruleset.value.lexicon_error || "词表校验未通过，请先修正后再继续";
      }
      return "词表与规则版本已确认，将写入 manifest 与报告";
    case 4:
      if (preflightLoading.value) return "正在预检…";
      if (preflightError.value) return preflightError.value;
      if (!preflight.value) return "预检结果尚未返回";
      if (preflight.value.blocking_errors.length > 0) return preflight.value.blocking_errors[0];
      return `将写入 ${preflight.value.estimated_files} 个文件，${approxSize(preflight.value.estimated_bytes)}；预计用时数秒`;
    default:
      return "";
  }
});

const nextDisabled = computed(() => {
  if (wizard.step === 1) return sessionsLoading.value || wizard.selectedCount === 0;
  if (wizard.step === 2) return false;
  if (wizard.step === 3) {
    return rulesetLoading.value || !ruleset.value || ruleset.value.lexicon_valid === false;
  }
  if (wizard.step === 4) {
    return (
      preflightLoading.value ||
      !!preflightError.value ||
      !preflight.value ||
      preflight.value.blocking_errors.length > 0 ||
      wizard.running
    );
  }
  return false;
});

async function loadSessions(): Promise<void> {
  const token = ++listToken;
  sessionsLoading.value = sessions.value.length === 0;
  try {
    const res = await api.listSessions({});
    if (token !== listToken) return;
    sessions.value = res.sessions;
    app.sessionCount = res.total;
  } catch (err) {
    if (token === listToken) toast.show(toApiError(err).message, "warn");
  } finally {
    if (token === listToken) sessionsLoading.value = false;
  }
}

watch([() => app.traceChanges, () => app.scan.doneTick], () => {
  if (wizard.step === 1) void loadSessions();
});

async function loadRuleset(): Promise<void> {
  rulesetLoading.value = true;
  rulesetError.value = null;
  try {
    ruleset.value = await api.getRulesetSummary();
  } catch (err) {
    rulesetError.value = toApiError(err).message;
  } finally {
    rulesetLoading.value = false;
  }
}

async function runPreflight(): Promise<void> {
  const token = ++preToken;
  preflightLoading.value = true;
  preflightError.value = null;
  try {
    const dto = await api.preflight({
      session_ids: [...wizard.selectedIds],
      profile: wizard.profile,
      out_dir: wizard.outDir,
    });
    if (token !== preToken) return;
    preflight.value = dto;
  } catch (err) {
    if (token !== preToken) return;
    preflight.value = null;
    preflightError.value = toApiError(err).message;
  } finally {
    if (token === preToken) preflightLoading.value = false;
  }
}

async function pickDir(): Promise<void> {
  try {
    const dir = await api.pickDirectory();
    if (!dir) return;
    wizard.outDir = dir;
    if (wizard.step === 4) await runPreflight();
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}

function prev(): void {
  if (wizard.step > 1) wizard.goStep(wizard.step - 1);
}

function openConfirm(source: "switch" | "next"): void {
  confirmSource.value = source;
  confirmOpen.value = true;
}

function onSelectProfile(p: Profile): void {
  if (p === wizard.profile) return;
  if (p === "internal") {
    openConfirm("switch");
  } else {
    wizard.setProfile("annotation");
  }
}

function onUseAnnotation(): void {
  confirmOpen.value = false;
  wizard.setProfile("annotation");
}

function onConfirmInternal(): void {
  confirmOpen.value = false;
  wizard.confirmInternal();
  if (confirmSource.value === "next" && wizard.step === 2) {
    wizard.goStep(3);
  }
}

function onModalToggle(open: boolean): void {
  confirmOpen.value = open;
}

async function doStartExport(): Promise<void> {
  const ok = await wizard.startExport();
  if (!ok) {
    toast.show(wizard.startError || "启动导出失败", "warn");
  }
}

async function next(): Promise<void> {
  if (nextDisabled.value) return;
  if (wizard.step === 1) {
    wizard.goStep(2);
    return;
  }
  if (wizard.step === 2) {
    if (wizard.profile === "internal" && !wizard.internalConfirmed) {
      openConfirm("next");
      return;
    }
    wizard.goStep(3);
    return;
  }
  if (wizard.step === 3) {
    wizard.goStep(4);
    return;
  }
  if (wizard.step === 4) {
    await doStartExport();
  }
}

function onStepperGo(step: number): void {
  if (wizard.running) return;
  wizard.goStep(step);
}

function onViewReport(sessionId: string): void {
  ui.navigate("detail", { id: sessionId, tab: "p-report" });
}

async function onRetry(jobId: string): Promise<void> {
  const ok = await wizard.retryFailed(jobId);
  if (!ok) toast.show(wizard.startError || "重试启动失败", "warn");
}

async function onRetryAll(): Promise<void> {
  const ok = await wizard.retryFailed();
  if (!ok) toast.show(wizard.startError || "重试启动失败", "warn");
}

function onBackPreflight(): void {
  wizard.backToPreflight();
}

function onAdjustLexicon(): void {
  ui.navigate("rules");
}

async function onContinue(): Promise<void> {
  const settings = await app.ensureSettings();
  wizard.continueExport(settings.default_profile);
}

watch(
  () => wizard.step,
  (step) => {
    if (step === 1) void loadSessions();
    if (step === 3) void loadRuleset();
    if (step === 4) void runPreflight();
  },
);

watch(
  () => wizard.profile,
  () => {
    if (wizard.step === 4) void runPreflight();
  },
);

watch(
  [() => wizard.step, () => wizard.profile],
  ([step, profile]) => {
    if (!hashReady.value) return;
    if (ui.route.view !== "wizard") return;
    if (ui.route.step === step && ui.route.profile === profile) return;
    ui.patchRoute({ step, profile });
  },
);

onMounted(async () => {
  offExport = api.onExportProgress((p) => wizard.applyProgress(p));
  pollTimer = setInterval(() => {
    if (wizard.runState === "running" && wizard.batchId) void wizard.finalizeBatch();
    else wizard.maybeFinalize();
  }, 250);

  wizard.applyRoute(ui.route);
  await Promise.all([app.ensureSettings().catch(() => null), loadSessions(), loadRuleset()]);
  if (!wizard.initialized) {
    const def = app.settings?.default_profile ?? "annotation";
    if (!ui.route.profile && def !== wizard.profile) {
      wizard.setProfile(def);
    }
    wizard.initialized = true;
  }
  hashReady.value = true;
  if (ui.route.view === "wizard") {
    if (ui.route.step !== wizard.step || ui.route.profile !== wizard.profile) {
      ui.patchRoute({ step: wizard.step, profile: wizard.profile });
    }
  }
});

onBeforeUnmount(() => {
  if (offExport) offExport();
  if (pollTimer) clearInterval(pollTimer);
  pollTimer = null;
  offExport = null;
});
</script>

<template>
  <section class="view" id="view-wizard" aria-label="导出向导" data-testid="view-wizard">
    <div class="page-head">
      <div>
        <h1 class="page-title">导出脱敏数据包</h1>
        <p class="page-sub">选择档位与词表，经预检后导出带审计信息的标注包</p>
      </div>
      <div class="page-actions">
        <span
          class="sr-only"
          data-testid="wizard-state"
          :data-step="wizard.step"
          :data-profile="wizard.profile"
          :data-confirmed="String(wizard.internalConfirmed)"
        >step={{ wizard.step }} · profile={{ wizard.profile }} · {{ wizard.internalConfirmed ? "confirmed" : "unconfirmed" }}</span>
        <TlButton variant="plain" data-testid="wizard-later" @click="ui.navigate('sessions')">稍后再说</TlButton>
      </div>
    </div>

    <Stepper :step="wizard.step" :locked="wizard.running || wizard.step === 5" @go="onStepperGo" />

    <div class="wiz-card">
      <StepPick
        v-if="wizard.step === 1"
        :sessions="sessions"
        :loading="sessionsLoading"
        :selected-ids="wizard.selectedIds"
        @toggle="wizard.toggleSelect($event)"
        @go-home="ui.navigate('home')"
      />

      <StepProfile
        v-else-if="wizard.step === 2"
        :profile="wizard.profile"
        @select="onSelectProfile"
      />

      <StepLexicon
        v-else-if="wizard.step === 3"
        :profile="wizard.profile"
        :ruleset="ruleset"
        :loading="rulesetLoading"
        :error="rulesetError"
        @edit-lexicon="ui.navigate('rules')"
        @view-rules="ui.navigate('rules')"
        @retry="loadRuleset"
      />

      <StepPreflight
        v-else-if="wizard.step === 4"
        :dto="preflight"
        :loading="preflightLoading"
        :error="preflightError"
        :profile="wizard.profile"
        @retry="runPreflight"
        @pick-dir="pickDir"
      />

      <template v-else>
        <StepRunning v-if="!wizard.result" />
        <StepResult
          v-else
          :result="wizard.result"
          @view-report="onViewReport"
          @retry="onRetry"
          @retry-all="onRetryAll"
          @back-preflight="onBackPreflight"
          @adjust-lexicon="onAdjustLexicon"
          @continue="onContinue"
        />
      </template>

      <div v-if="wizard.step !== 5" class="wiz-foot">
        <div class="wiz-hint" data-testid="wizard-hint">
          <TlIcon name="shield" />
          <span>{{ hint }}</span>
        </div>
        <div class="wiz-actions">
          <TlButton variant="plain" data-testid="wizard-back" :disabled="wizard.step === 1" @click="prev">
            上一步
          </TlButton>
          <TlButton
            variant="primary"
            data-testid="wizard-next"
            :disabled="nextDisabled"
            @click="next"
          >
            {{ wizard.step === 4 ? "开始导出" : "下一步" }}
          </TlButton>
        </div>
      </div>
    </div>

    <TlModal :open="confirmOpen" title="切换到 internal 档？" @update:open="onModalToggle">
      <p>
        internal 档保留更多上下文，仅限本人复盘使用，请勿交付给他人。对外交付请使用 annotation 档。确认切换后将标记为已确认。
      </p>
      <template #footer>
        <TlButton variant="plain" data-testid="internal-use-annotation" @click="onUseAnnotation">
          改用 annotation
        </TlButton>
        <TlButton variant="primary" data-testid="internal-confirm" @click="onConfirmInternal">
          确认切换
        </TlButton>
      </template>
    </TlModal>
  </section>
</template>
