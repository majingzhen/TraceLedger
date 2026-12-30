// 词表 store：加载词表与规则集摘要、立即保存、结构化校验问题定位、导出指纹变更标记（FR-5.6）。
import { defineStore } from "pinia";
import { computed, ref } from "vue";
import * as api from "../api";
import {
  ApiError,
  toApiError,
  type LexiconDto,
  type LexiconEntry,
  type RulesetSummaryDto,
  type ValidationIssueDto,
} from "../api/types";

export interface SaveLexiconOutcome {
  ok: boolean;
  dto?: LexiconDto;
  error?: ApiError;
  hashChanged?: boolean;
}

export const useLexiconStore = defineStore("lexicon", () => {
  const dto = ref<LexiconDto | null>(null);
  const summary = ref<RulesetSummaryDto | null>(null);
  const loading = ref(false);
  const loaded = ref(false);
  const error = ref<string | null>(null);
  const saving = ref(false);
  /** 最近一次保存失败返回的结构化校验问题（按 index/field 定位行） */
  const issues = ref<ValidationIssueDto[]>([]);
  const lastSaveError = ref<string | null>(null);
  /** FR-5.6：本次进入页面后保存导致词表哈希变化，显示「已影响导出指纹」直到下次进入页面 */
  const fingerprintTouched = ref(false);

  const entries = computed<LexiconEntry[]>(() => dto.value?.entries ?? []);
  const total = computed(() => dto.value?.total ?? entries.value.length);
  const enabled = computed(() => dto.value?.enabled ?? entries.value.filter((e) => e.enabled).length);
  const exactCount = computed(() => entries.value.filter((e) => e.type === "exact").length);
  const regexCount = computed(() => entries.value.filter((e) => e.type === "regex").length);

  const firstError = computed<string | null>(() => {
    if (issues.value.length > 0) return issues.value[0].message;
    if (lastSaveError.value) return lastSaveError.value;
    if (dto.value && dto.value.valid === false) return dto.value.error || "词表文件格式非法";
    return null;
  });

  /** 词表整体是否通过校验（持久化状态 + 本次失败问题） */
  const valid = computed(() => dto.value?.valid !== false && issues.value.length === 0 && !lastSaveError.value);

  /** 进入规则页时调用：清除上一次进入留下的指纹变更标记，并重新加载数据。 */
  async function enterPage(): Promise<void> {
    fingerprintTouched.value = false;
    await load();
  }

  async function load(): Promise<void> {
    loading.value = true;
    error.value = null;
    try {
      const [lex, sum] = await Promise.all([api.getLexicon(), api.getRulesetSummary()]);
      dto.value = lex;
      summary.value = sum;
      loaded.value = true;
      issues.value = [];
      lastSaveError.value = null;
    } catch (err) {
      error.value = toApiError(err).message;
    } finally {
      loading.value = false;
    }
  }

  function issueForRow(index: number | null | undefined): ValidationIssueDto | null {
    if (index === null || index === undefined) return null;
    return issues.value.find((i) => i.index === index) ?? null;
  }

  function clearErrors(): void {
    issues.value = [];
    lastSaveError.value = null;
  }

  /**
   * 立即保存：成功更新 dto 与摘要中的词表字段并返回 hashChanged；失败保留原列表并记录 issues。
   */
  async function save(nextEntries: LexiconEntry[]): Promise<SaveLexiconOutcome> {
    if (saving.value) {
      return { ok: false, error: new ApiError("LEXICON_BUSY", "正在保存，请稍候") };
    }
    saving.value = true;
    issues.value = [];
    lastSaveError.value = null;
    const prevHash = dto.value?.hash ?? "";
    try {
      const next = await api.saveLexicon(nextEntries.map((e) => ({ ...e })));
      dto.value = next;
      const hashChanged = next.hash !== prevHash;
      if (hashChanged) fingerprintTouched.value = true;
      if (summary.value) {
        summary.value = {
          ...summary.value,
          lexicon_hash: next.hash,
          lexicon_hash_short: next.hash_short,
          lexicon_entries: next.total,
          lexicon_enabled: next.enabled,
          lexicon_valid: next.valid,
          lexicon_error: next.error ?? null,
          lexicon_mtime: next.mtime ?? null,
        };
      }
      return { ok: true, dto: next, hashChanged };
    } catch (err) {
      const apiErr = toApiError(err);
      lastSaveError.value = apiErr.message;
      issues.value = apiErr.issues ?? [];
      return { ok: false, error: apiErr };
    } finally {
      saving.value = false;
    }
  }

  return {
    dto,
    summary,
    loading,
    loaded,
    error,
    saving,
    issues,
    lastSaveError,
    fingerprintTouched,
    entries,
    total,
    enabled,
    exactCount,
    regexCount,
    firstError,
    valid,
    enterPage,
    load,
    save,
    issueForRow,
    clearErrors,
  };
});
