<script setup lang="ts">
// 数据源行：等宽路径输入 + 测试（可读含 0 个才保存并通知父级触发扫描）+ 浏览目录 + 恢复自动探测。
import { computed, onMounted, ref, watch } from "vue";
import { harnessInfo, type HarnessId } from "../../utils/harnesses";
import * as api from "../../api";
import { toApiError, type SourceProbeDto } from "../../api/types";
import TlButton from "../ui/TlButton.vue";
import TlBadge from "../ui/TlBadge.vue";
import TlIcon from "../ui/TlIcon.vue";

const props = withDefaults(
  defineProps<{
    harness: HarnessId;
    title: string;
    desc: string;
    settingValue?: string | null;
    probe?: SourceProbeDto | null;
    disabled?: boolean;
  }>(),
  { settingValue: null, probe: null, disabled: false },
);

const emit = defineEmits<{
  (e: "saved", payload: { harness: string; key: SourceKey; path: string; text: string }): void;
  (e: "reset", payload: { harness: string; key: SourceKey }): void;
}>();

type ResultTone = "ok" | "warn" | "error";
interface ResultState {
  ok: boolean;
  tone: ResultTone;
  text: string;
}

type SourceKey = `${HarnessId}_root`;
const short = computed(() => harnessInfo(props.harness)!.short);
const fieldKey = computed<SourceKey>(() => `${props.harness}_root`);
const hasOverride = computed(() => !!props.settingValue && props.settingValue.trim().length > 0);
const fallbackDefault = computed(() => harnessInfo(props.harness)!.root);
const resolvedDefault = computed(() => props.probe?.root || fallbackDefault.value);

const input = ref("");
const pending = ref(false);
const actionBusy = ref(false);
const result = ref<ResultState | null>(null);

const testDisabled = computed(() => pending.value || actionBusy.value || props.disabled);
const resetDisabled = computed(() => pending.value || actionBusy.value || props.disabled);

function syncInputFromProps(): void {
  input.value = props.settingValue && props.settingValue.trim() ? props.settingValue : resolvedDefault.value;
}

onMounted(() => {
  syncInputFromProps();
});

watch(
  [() => props.settingValue, () => props.probe?.root],
  () => {
    // 用户测试失败时输入框保留输入；仅在外部值变化（保存/重置/探测刷新）时同步
    if (pending.value || actionBusy.value) return;
    syncInputFromProps();
  },
);

function onInput(ev: Event): void {
  input.value = (ev.target as HTMLInputElement).value;
}

async function runTest(): Promise<void> {
  if (testDisabled.value) return;
  const path = input.value.trim();
  if (!path) {
    result.value = { ok: false, tone: "error", text: "不可读：路径不能为空" };
    return;
  }
  pending.value = true;
  result.value = null;
  try {
    const res = await api.testSource(props.harness, path);
    const st = res.probe.status;
    let outcome: ResultState;
    if (st.status === "found") {
      const n = res.session_count;
      outcome =
        n > 0
          ? { ok: true, tone: "ok", text: `可读 · 已发现 ${n} 个会话` }
          : { ok: true, tone: "warn", text: "可读 · 未发现会话" };
    } else if (st.status === "empty") {
      outcome = { ok: true, tone: "warn", text: "可读 · 未发现会话" };
    } else if (st.status === "not_found") {
      outcome = { ok: false, tone: "error", text: "不可读：路径不存在" };
    } else {
      outcome = { ok: false, tone: "error", text: `不可读：${st.reason || "无法读取目录"}` };
    }
    if (outcome.ok) {
      try {
        await api.updateSettings({ [fieldKey.value]: path });
        result.value = outcome;
        emit("saved", { harness: props.harness, key: fieldKey.value, path, text: outcome.text });
      } catch (err) {
        result.value = { ok: false, tone: "error", text: `保存失败：${toApiError(err).message}` };
      }
    } else {
      result.value = outcome;
    }
  } catch (err) {
    result.value = { ok: false, tone: "error", text: `不可读：${toApiError(err).message}` };
  } finally {
    pending.value = false;
  }
}

async function browse(): Promise<void> {
  if (testDisabled.value) return;
  try {
    const dir = await api.pickDirectory();
    if (!dir) return;
    input.value = dir;
    await runTest();
  } catch (err) {
    result.value = { ok: false, tone: "error", text: `选择目录失败：${toApiError(err).message}` };
  }
}

async function resetAuto(): Promise<void> {
  if (resetDisabled.value || !hasOverride.value) return;
  actionBusy.value = true;
  try {
    const key = fieldKey.value;
    await api.updateSettings({ [key]: null });
    result.value = null;
    emit("reset", { harness: props.harness, key });
  } catch (err) {
    result.value = { ok: false, tone: "error", text: `恢复失败：${toApiError(err).message}` };
  } finally {
    actionBusy.value = false;
  }
}
</script>

<template>
  <div class="set-row" :data-testid="`ds-row-${short}`">
    <div class="lab">
      <div class="t">{{ props.title }}</div>
      <div class="d">{{ props.desc }}</div>
    </div>
    <div class="set-ctrl src-ctrl">
      <div class="path-field">
        <input
          class="path-input"
          type="text"
          :value="input"
          :data-testid="`ds-set-${short}`"
          :aria-label="props.title"
          :placeholder="resolvedDefault"
          spellcheck="false"
          autocomplete="off"
          @input="onInput"
          @keydown.enter.prevent="runTest"
        />
        <TlButton
          variant="plain"
          size="sm"
          :data-testid="`ds-test-${short}`"
          :disabled="testDisabled"
          @click="runTest"
        >
          {{ pending ? "正在测试…" : "测试" }}
        </TlButton>
        <TlButton
          variant="ghost"
          size="sm"
          :data-testid="`ds-browse-${short}`"
          :disabled="testDisabled"
          @click="browse"
        >
          浏览…
        </TlButton>
      </div>
      <div v-if="hasOverride" class="src-override">
        <TlBadge tone="blue">手动覆盖</TlBadge>
        <TlButton
          variant="ghost"
          size="sm"
          :data-testid="`ds-reset-${short}`"
          :disabled="resetDisabled"
          @click="resetAuto"
        >
          恢复自动探测
        </TlButton>
      </div>
      <div
        v-if="pending"
        class="src-result pending"
        :data-testid="`ds-result-${short}`"
        role="status"
      >
        <span>正在测试…</span>
      </div>
      <div
        v-else-if="result"
        class="src-result"
        :class="result.tone"
        :data-testid="`ds-result-${short}`"
        role="status"
      >
        <TlIcon :name="result.ok ? 'check' : 'warn'" />
        <span>{{ result.text }}</span>
      </div>
    </div>
  </div>
</template>
