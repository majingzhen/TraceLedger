<script setup lang="ts">
// 步骤 5 运行态：四阶段进度（align/redact/pack/rescan）+ 多会话进度 + 取消。
import { computed } from "vue";
import { STAGE_ORDER, useWizardStore, type StageView } from "../../stores/wizard";
import { useSessionsStore } from "../../stores/sessions";
import TlButton from "../ui/TlButton.vue";
import TlIcon from "../ui/TlIcon.vue";
import { useToast } from "../ui/useToast";
import { toApiError } from "../../api/types";

const wizard = useWizardStore();
const sessions = useSessionsStore();
const toast = useToast();

const currentJobId = computed(() => {
  for (const id of wizard.jobIds) {
    const st = wizard.jobStates[id];
    if (st !== "succeeded" && st !== "failed" && st !== "cancelled") return id;
  }
  return wizard.jobIds[wizard.jobIds.length - 1] ?? "";
});

const currentEvent = computed(() => {
  for (let i = wizard.events.length - 1; i >= 0; i--) {
    if (wizard.events[i].job_id === currentJobId.value) return wizard.events[i];
  }
  return wizard.events.length > 0 ? wizard.events[wizard.events.length - 1] : null;
});

const sessionIndex = computed(() => (currentEvent.value?.session_index ?? 0) + 1);
const sessionTotal = computed(() => currentEvent.value?.session_total ?? wizard.jobIds.length);
const currentTitle = computed(() => {
  const sid = currentEvent.value?.session_id ?? "";
  if (!sid) return "";
  const found = sessions.list.find((s) => s.id === sid);
  return found?.title || sid;
});

const stages = computed<StageView[]>(() => {
  if (!currentJobId.value) {
    return STAGE_ORDER.map((stage) => ({ stage, state: "pending", detail: null }));
  }
  return wizard.stagesFor(currentJobId.value);
});

function stageClass(state: string): Record<string, boolean> {
  return { run: state === "running", done: state === "done", failed: state === "failed" };
}

async function onCancel(): Promise<void> {
  try {
    await wizard.cancelExport();
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}
</script>

<template>
  <div class="wiz-panel on" data-testid="wiz-panel-running">
    <div class="wiz-h">正在导出…</div>
    <p class="wiz-d">请勿关闭应用。导出只写入本地目录，不会发起任何网络上传。</p>
    <p v-if="sessionTotal > 1 && currentTitle" class="wiz-d" data-testid="export-current-session">
      第 {{ sessionIndex }}/{{ sessionTotal }} 个会话 · {{ currentTitle }}
    </p>

    <div class="exp-stages" data-testid="export-stages">
      <div
        v-for="s in stages"
        :key="s.stage"
        class="stage"
        :class="stageClass(s.state)"
        :data-testid="`exp-stage-${s.stage}`"
        :data-state="s.state"
      >
        <span class="s-ico"><TlIcon name="check" /></span>
        <span>{{ {
          align: "对齐文件与 Git 变更",
          redact: "脱敏 RedactEngine",
          pack: "打包 Packager",
          rescan: "整包复扫",
        }[s.stage] }}</span>
        <span class="s-note">{{ s.detail ?? "" }}</span>
      </div>
    </div>

    <div class="wiz-btns">
      <TlButton
        variant="plain"
        data-testid="export-cancel"
        :disabled="wizard.cancelling"
        @click="onCancel"
      >
        {{ wizard.cancelling ? "正在取消…" : "取消导出" }}
      </TlButton>
    </div>
  </div>
</template>
