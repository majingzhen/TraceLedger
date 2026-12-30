<script setup lang="ts">
// 规则与词表页：三张统计卡 + 业务词表即时保存（增/改/删/开关/导入/导出/校验拦截）+ 只读内置规则类别。
import { computed, onMounted, ref } from "vue";
import * as api from "../api";
import { toApiError, type LexiconEntry, type ValidationIssueDto } from "../api/types";
import { useLexiconStore } from "../stores/lexicon";
import TlButton from "../components/ui/TlButton.vue";
import TlBadge from "../components/ui/TlBadge.vue";
import TlIcon from "../components/ui/TlIcon.vue";
import TlModal from "../components/ui/TlModal.vue";
import TlSkeleton from "../components/ui/TlSkeleton.vue";
import LexiconTable from "../components/rules/LexiconTable.vue";
import LexiconEditorModal from "../components/rules/LexiconEditorModal.vue";
import ImportErrorsModal from "../components/rules/ImportErrorsModal.vue";
import RuleCategoryCard from "../components/rules/RuleCategoryCard.vue";
import { useToast } from "../components/ui/useToast";
import { shortHash4 } from "../utils/format";

const lex = useLexiconStore();
const toast = useToast();

const busy = ref(false);
const editorOpen = ref(false);
const editorIssue = ref<ValidationIssueDto | null>(null);
const delTarget = ref<{ index: number; entry: LexiconEntry } | null>(null);
const delOpen = ref(false);
const importConfirmOpen = ref(false);
const importedEntries = ref<LexiconEntry[]>([]);
const importErrorsOpen = ref(false);
const importErrors = ref<ValidationIssueDto[]>([]);
const importErrorMsg = ref<string | null>(null);

const SAVED_TOAST = "已保存 · 词表已更新，影响后续导出";

const pageError = computed(() => (lex.error && !lex.dto ? lex.error : null));
const initialLoading = computed(() => lex.loading && !lex.dto);
const summary = computed(() => lex.summary);
const dto = computed(() => lex.dto);

const versionText = computed(() => {
  const v = summary.value?.ruleset_version ?? "";
  if (!v) return "—";
  return v.startsWith("v") || v.startsWith("V") ? v : `v${v}`;
});
const hashFull = computed(() => summary.value?.lexicon_hash || dto.value?.hash || "");
const hashShort = computed(() => {
  const s = summary.value?.lexicon_hash_short || dto.value?.hash_short || "";
  return s || shortHash4(hashFull.value) || "—";
});
const categoriesCount = computed(() => summary.value?.categories.length ?? 0);
const valid = computed(() => lex.valid);
const firstError = computed(() => lex.firstError);
const canEdit = computed(() => !busy.value && !lex.saving && lex.loaded);
const importedEnabled = computed(() => importedEntries.value.filter((e) => e.enabled).length);

const delContent = computed(() => delTarget.value?.entry.content ?? "");

onMounted(() => {
  void lex.enterPage();
});

async function toggleEntry(index: number, value: boolean): Promise<void> {
  if (!canEdit.value) return;
  const next = lex.entries.map((e, i) => (i === index ? { ...e, enabled: value } : { ...e }));
  const res = await lex.save(next);
  if (res.ok) {
    if (res.hashChanged) toast.show(SAVED_TOAST);
  } else {
    toast.show(res.error?.message ?? "保存词表失败", "warn");
  }
}

function askDelete(index: number): void {
  const entry = lex.entries[index];
  if (!entry || !canEdit.value) return;
  delTarget.value = { index, entry };
  delOpen.value = true;
}

function cancelDelete(): void {
  delOpen.value = false;
  delTarget.value = null;
}

async function confirmDelete(): Promise<void> {
  const target = delTarget.value;
  delOpen.value = false;
  delTarget.value = null;
  if (!target) return;
  const next = lex.entries.filter((_, i) => i !== target.index);
  const res = await lex.save(next);
  if (res.ok) {
    if (res.hashChanged) toast.show(SAVED_TOAST);
  } else {
    toast.show(res.error?.message ?? "删除词条失败", "warn");
  }
}

function openAdd(): void {
  if (!canEdit.value) return;
  lex.clearErrors();
  editorIssue.value = null;
  editorOpen.value = true;
}

function onEditorToggle(open: boolean): void {
  if (open) {
    editorOpen.value = true;
    return;
  }
  editorOpen.value = false;
  editorIssue.value = null;
  // 关闭弹窗后清除未落盘的校验失败状态（磁盘词表未变）
  lex.clearErrors();
}

async function submitNew(entry: LexiconEntry): Promise<void> {
  const newIndex = lex.entries.length;
  const next = [...lex.entries.map((e) => ({ ...e })), entry];
  const res = await lex.save(next);
  if (res.ok) {
    editorOpen.value = false;
    editorIssue.value = null;
    toast.show(SAVED_TOAST);
    return;
  }
  const issue = lex.issueForRow(newIndex) ?? lex.issues[0] ?? null;
  editorIssue.value =
    issue ??
    ({
      index: newIndex,
      field: "content",
      code: res.error?.code ?? "error",
      message: res.error?.message ?? "保存词表失败",
    } satisfies ValidationIssueDto);
}

async function onImport(): Promise<void> {
  if (busy.value || lex.saving) return;
  busy.value = true;
  try {
    const path = await api.pickLexiconFile();
    if (!path) return;
    const text = await api.readLexiconFile(path);
    const parsed = await api.parseLexiconYaml(text);
    if (parsed.valid) {
      importedEntries.value = parsed.entries;
      importConfirmOpen.value = true;
      return;
    }
    importErrorMsg.value = parsed.error ?? "导入文件未通过词表校验";
    importErrors.value = parsed.issues ?? [];
    importErrorsOpen.value = true;
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  } finally {
    busy.value = false;
  }
}

async function confirmImport(): Promise<void> {
  importConfirmOpen.value = false;
  const entries = importedEntries.value.map((e) => ({ ...e }));
  const res = await lex.save(entries);
  if (res.ok) {
    toast.show(res.hashChanged ? SAVED_TOAST : "已导入词表 · 内容未变化");
  } else {
    toast.show(res.error?.message ?? "导入词表失败", "warn");
  }
}

async function onExport(): Promise<void> {
  if (busy.value || lex.saving) return;
  busy.value = true;
  try {
    const path = await api.pickSavePath("business_lexicon.yaml");
    if (!path) return;
    const written = await api.writeLexiconFile(path);
    const parts = (written || path).split(/[\\/]/);
    const name = parts[parts.length - 1] || "business_lexicon.yaml";
    toast.show(`已导出 ${name}`);
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <section class="view" id="view-rules" aria-label="规则与词表" data-testid="view-rules">
    <div class="page-head">
      <div>
        <h1 class="page-title">规则与词表</h1>
        <p class="page-sub">规则驱动、可审计、可复现。内置规则只读，业务词表可编辑，保存前自动校验。</p>
      </div>
      <div class="page-actions">
        <TlButton
          variant="plain"
          icon="doc"
          data-testid="lex-import"
          :disabled="busy || lex.saving || initialLoading"
          @click="onImport"
        >
          导入 YAML
        </TlButton>
        <TlButton
          variant="plain"
          icon="export"
          data-testid="lex-export"
          :disabled="busy || lex.saving || initialLoading"
          @click="onExport"
        >
          导出 YAML
        </TlButton>
        <TlButton
          variant="primary"
          icon="plus"
          data-testid="lex-add"
          :disabled="!canEdit"
          @click="openAdd"
        >
          新增条目
        </TlButton>
      </div>
    </div>

    <div v-if="pageError" class="card pad err-card" data-testid="rules-error">
      <div class="err-box">
        <TlIcon name="warn" />
        <div>
          <div>{{ pageError }}</div>
          <TlButton size="sm" variant="plain" style="margin-top: 8px" data-testid="rules-retry" @click="lex.load()">
            重试
          </TlButton>
        </div>
      </div>
    </div>

    <template v-else-if="initialLoading">
      <div class="stats3">
        <div v-for="i in 3" :key="i" class="card stat-card">
          <TlSkeleton width="42%" height="12px" />
          <div style="margin-top: 10px"><TlSkeleton width="62%" height="22px" /></div>
          <div style="margin-top: 8px"><TlSkeleton width="80%" height="11px" /></div>
        </div>
      </div>
      <div class="card card-pad-lg">
        <div class="sk-stack">
          <TlSkeleton width="30%" height="16px" />
          <TlSkeleton width="100%" height="44px" radius="12px" />
          <TlSkeleton width="100%" height="44px" radius="12px" />
          <TlSkeleton width="100%" height="44px" radius="12px" />
        </div>
      </div>
    </template>

    <template v-else-if="dto && summary">
      <div class="stats3">
        <div class="card stat-card" data-testid="stat-version">
          <div class="lab"><TlIcon name="rules" />规则集版本</div>
          <div class="val">
            {{ versionText }}
            <TlBadge tone="blue">annotation</TlBadge>
            <TlBadge tone="gray">internal</TlBadge>
          </div>
          <div class="sub">ruleset.default.yaml · {{ categoriesCount }} 个内置类别</div>
        </div>
        <div class="card stat-card" data-testid="stat-hash">
          <div class="lab"><TlIcon name="shield" />当前词表哈希</div>
          <div class="val mono" :title="hashFull" data-testid="stat-hash-value">{{ hashShort }}</div>
          <div class="sub">写入每次导出的 manifest 与脱敏报告</div>
        </div>
        <div class="card stat-card" data-testid="stat-entries">
          <div class="lab"><TlIcon name="doc" />业务词表条目</div>
          <div class="val" data-testid="stat-entries-value">
            {{ lex.total }}
            <TlBadge tone="green">启用 {{ lex.enabled }}</TlBadge>
          </div>
          <div class="sub">精确 {{ lex.exactCount }} 条 · 正则 {{ lex.regexCount }} 条</div>
        </div>
      </div>

      <div class="card lex-card" data-testid="lexicon-card">
        <div class="card-head">
          <div>
            <h3>业务词表</h3>
            <p>修改后立即影响导出口径与词表哈希；非法正则会被拦截，不允许用于导出。</p>
          </div>
          <div class="card-actions">
            <TlBadge
              v-if="lex.fingerprintTouched"
              tone="orange"
              data-testid="lex-fingerprint-badge"
            >
              已影响导出指纹
            </TlBadge>
            <TlBadge
              v-if="valid"
              tone="green"
              dot
              data-testid="lex-valid-badge"
            >
              词表校验通过
            </TlBadge>
            <TlBadge
              v-else
              tone="red"
              dot
              data-testid="lex-valid-badge"
              :title="firstError ?? '词表校验失败'"
            >
              词表校验失败
            </TlBadge>
          </div>
        </div>

        <LexiconTable
          :entries="lex.entries"
          :issues="lex.issues"
          :disabled="!canEdit"
          @toggle="toggleEntry"
          @delete="askDelete"
        />

        <div class="lex-foot">
          <template v-if="valid">
            <TlIcon name="check" />
            <span data-testid="lex-foot-status">词表校验通过 · {{ lex.total }} 条规则全部合法</span>
          </template>
          <template v-else>
            <TlIcon name="warn" class="warn" />
            <span class="bad" data-testid="lex-foot-status">校验失败：{{ firstError }} · 导出已阻断</span>
          </template>
          <span class="right" data-testid="lex-mtime">
            最近修改 {{ dto.mtime || "—" }} · 变更后请重新预检
          </span>
        </div>
      </div>

      <div class="sec">
        <div class="sec-head">
          <h2 class="sec-title">
            内置规则类别
            <span class="locked" data-testid="rules-readonly"><TlIcon name="lock" />只读</span>
          </h2>
          <span class="sec-note">替换示例来自 ruleset.default.yaml</span>
        </div>
        <div class="rule-grid" data-testid="rule-grid">
          <RuleCategoryCard
            v-for="cat in summary.categories"
            :key="cat.id"
            :category="cat"
          />
        </div>
      </div>
    </template>

    <!-- 新增词条弹窗 -->
    <LexiconEditorModal
      :open="editorOpen"
      :saving="lex.saving"
      :issue="editorIssue"
      @update:open="onEditorToggle"
      @submit="submitNew"
    />

    <!-- 删除确认 -->
    <TlModal
      :open="delOpen"
      title="删除词条"
      width="420px"
      data-testid="del-modal"
      @update:open="delOpen = $event"
    >
      <p data-testid="del-confirm-text">删除词条「{{ delContent }}」？删除后立即影响导出哈希</p>
      <template #footer>
        <TlButton variant="plain" data-testid="del-cancel" @click="cancelDelete">取消</TlButton>
        <TlButton variant="primary" data-testid="del-confirm" @click="confirmDelete">确认删除</TlButton>
      </template>
    </TlModal>

    <!-- 导入确认 -->
    <TlModal
      :open="importConfirmOpen"
      title="导入词表"
      width="440px"
      data-testid="import-confirm-modal"
      @update:open="importConfirmOpen = $event"
    >
      <p data-testid="import-confirm-text">
        替换当前词表？共 {{ importedEntries.length }} 条（启用 {{ importedEnabled }}）
      </p>
      <p class="imp-sub">确认后将立即保存并影响后续导出的词表哈希。</p>
      <template #footer>
        <TlButton variant="plain" data-testid="import-cancel" @click="importConfirmOpen = false">取消</TlButton>
        <TlButton variant="primary" data-testid="import-confirm" @click="confirmImport">确认替换</TlButton>
      </template>
    </TlModal>

    <!-- 导入错误列表 -->
    <ImportErrorsModal
      :open="importErrorsOpen"
      :errors="importErrors"
      :message="importErrorMsg"
      @update:open="importErrorsOpen = $event"
    />
  </section>
</template>
