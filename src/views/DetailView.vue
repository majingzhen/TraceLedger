<script setup lang="ts">
// 会话详情：头部 + 时间线/工具/文件/Git/报告 Tab + 归档/失败降级态；tab 写回 hash。
import { computed, ref, shallowRef, watch } from "vue";
import * as api from "../api";
import { ApiError, toApiError, type FileRef, type SessionGitDto, type SessionRunDto, type SessionSourceInfo, type Task } from "../api/types";
import type { DetailTab } from "../router";
import { useUiStore } from "../stores/ui";
import { useAppStore } from "../stores/app";
import { useWizardStore } from "../stores/wizard";
import { useTasksStore } from "../stores/tasks";
import TlButton from "../components/ui/TlButton.vue";
import TlModal from "../components/ui/TlModal.vue";
import { appendLinks, taskLabel } from "../components/tasks/traceLinks";
import TlIcon from "../components/ui/TlIcon.vue";
import TlSegmented from "../components/ui/TlSegmented.vue";
import TlSkeleton from "../components/ui/TlSkeleton.vue";
import TlEmpty from "../components/ui/TlEmpty.vue";
import HarnessBadge from "../components/common/HarnessBadge.vue";
import StatusBadge from "../components/common/StatusBadge.vue";
import Timeline from "../components/detail/Timeline.vue";
import Inspector from "../components/detail/Inspector.vue";
import ToolsPanel from "../components/detail/ToolsPanel.vue";
import FilesPanel from "../components/detail/FilesPanel.vue";
import GitPanel from "../components/detail/GitPanel.vue";
import ArchivedPanel from "../components/detail/ArchivedPanel.vue";
import FailedPanel from "../components/detail/FailedPanel.vue";
import ReportPanel from "../components/detail/ReportPanel.vue";
import { useToast } from "../components/ui/useToast";
import { formatDateTime, formatDuration, parseDate } from "../utils/format";
import { buildTimeline } from "../utils/timeline";

const ui = useUiStore();
const app = useAppStore();
const wizard = useWizardStore();
const tasks = useTasksStore();
const toast = useToast();

// 大会话有数千步骤，只读展示无需深层响应式
const dto = shallowRef<SessionRunDto | null>(null);
const gitDto = shallowRef<SessionGitDto | null>(null);
const sourceInfo = ref<SessionSourceInfo | null>(null);
const loading = ref(true);
const error = ref<string | null>(null);
const metaOpen = ref(true);
const overviewOpen = ref(false);
const selectedTurns = ref<number[]>([]);
const taskDialog = ref(false);
const taskOptions = shallowRef<Task[]>([]);
const targetId = ref("");
const linking = ref(false);
const linkError = ref("");

const id = computed(() => ui.route.id ?? "");
const tab = computed<DetailTab>(() => (ui.route.tab as DetailTab) || "p-timeline");
const session = computed(() => dto.value?.session ?? null);
const run = computed(() => dto.value?.run ?? null);
const status = computed(() => session.value?.status ?? "parsed");
const isParsed = computed(() => status.value === "parsed" && !!run.value);
const timelineNodes = computed(() => buildTimeline(run.value?.steps ?? []));
watch(dto, () => {
  selectedTurns.value = [];
  taskDialog.value = false;
});

async function openTaskPicker() {
  if (linking.value || !selectedTurns.value.length) return;
  taskDialog.value = true;
  targetId.value = "";
  linkError.value = "";
  taskOptions.value = [];
  linking.value = true;
  try {
    taskOptions.value = (await api.listTasks()).filter((task) => !task.read_only);
  } catch (err) {
    linkError.value = toApiError(err).message;
  } finally {
    linking.value = false;
  }
}

async function linkTurns(goal: "work" | "harbor") {
  const source = dto.value;
  if (!source || linking.value || !selectedTurns.value.length) return;
  const target = taskOptions.value.find((task) => task.task_id === targetId.value);
  const turns = new Set(selectedTurns.value);
  linking.value = true;
  linkError.value = "";
  try {
    const saved = await appendLinks(target ?? null, async (task) => {
      const [session] = await api.findTaskSources(task, [source.session.id], null);
      if (source !== dto.value || !session?.source_digest || session.source_digest !== source.source_digest) {
        throw new ApiError("TRACE_STALE", "来源已更新，请重新打开会话并重新选择轮次");
      }
      const steps = session.steps.filter((step) => turns.has(step.turn));
      if (new Set(steps.map((step) => step.turn)).size !== turns.size) {
        throw new ApiError("TRACE_STALE", "找不到原轮次，请重新选择");
      }
      return steps.map((step) => step.link);
    });
    if (source === dto.value && taskDialog.value) {
      taskDialog.value = false;
      tasks.targets.set(saved.task_id, goal);
      ui.goTask(saved.task_id);
    }
  } catch (err) {
    linkError.value = toApiError(err).message;
  } finally {
    linking.value = false;
  }
}
const inspectorFiles = computed<FileRef[]>(() =>
  (dto.value?.collected_files ?? []).map((f) => ({
    path: f.rel_path || f.path,
    role: f.role,
    sha256: f.sha256,
    size: f.size,
    mime: f.mime,
  })),
);
const retrying = computed(() => app.scan.running || app.scan.starting);

const durationMs = computed<number | null>(() => {
  const s = session.value;
  if (s?.duration_ms != null) return s.duration_ms;
  const start = parseDate(run.value?.started_at ?? s?.started_at);
  const end = parseDate(run.value?.ended_at ?? s?.ended_at);
  if (start && end) return end.getTime() - start.getTime();
  return null;
});

const title = computed(() => session.value?.title || id.value || "会话详情");
const tabOptions = computed(() => [
  { value: "p-timeline", label: "轨迹" },
  { value: "p-tools", label: "工具统计" },
  { value: "p-files", label: "文件", count: dto.value?.collected_files.length ?? 0 },
  { value: "p-git", label: "Git", count: gitDto.value?.git?.diff_refs.length ?? 0 },
  { value: "p-report", label: "报告" },
]);

const sourceOpenDir = computed(() => sourceInfo.value?.open_dir || "");
const errorReason = computed(
  () => session.value?.archived_reason || session.value?.error || session.value?.summary || "原始归档，未识别到结构化步骤",
);

// Git 对齐要启动 git 进程，单独在后台加载，不阻塞轨迹展示
async function loadGit(sid: string): Promise<void> {
  const result = await api.getSessionGit(sid).catch((): SessionGitDto => ({ git: null, reason: "git_failed" }));
  if (id.value === sid) gitDto.value = result;
}

async function load(): Promise<void> {
  const sid = id.value;
  if (!sid) {
    dto.value = null;
    loading.value = false;
    error.value = "缺少会话 id，无法加载详情";
    return;
  }
  loading.value = true;
  error.value = null;
  try {
    const [runDto, info] = await Promise.all([
      api.getSessionRun(sid),
      api.getSessionSourceInfo(sid).catch(() => null),
    ]);
    if (id.value !== sid) return;
    dto.value = runDto;
    sourceInfo.value = info;
    if (runDto.run) void loadGit(sid);
  } catch (err) {
    if (id.value === sid) {
      dto.value = null;
      sourceInfo.value = null;
      error.value = toApiError(err).message;
    }
  } finally {
    if (id.value === sid) loading.value = false;
  }
}

watch(
  () => id.value,
  () => {
    dto.value = null;
    gitDto.value = null;
    sourceInfo.value = null;
    void load();
  },
  { immediate: true },
);

watch(
  () => app.scan.doneTick,
  () => {
    if (app.scan.lastDone && !app.scan.lastDone.summary.cancelled && id.value) void load();
  },
);

watch(() => app.traceChanges, (ids) => {
  if (id.value && ids?.includes(id.value)) void load();
});

function backToList(): void {
  ui.navigate("sessions");
}

function setTab(value: string): void {
  ui.patchRoute({ tab: value as DetailTab });
}

function goFiles(): void {
  setTab("p-files");
}

async function openSource(): Promise<void> {
  try {
    let info = sourceInfo.value;
    if (!info) {
      info = await api.getSessionSourceInfo(id.value);
      sourceInfo.value = info;
    }
    await api.openLocalPath(info.open_dir);
    toast.show("已打开源目录");
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}

async function exportThis(): Promise<void> {
  if (status.value === "failed") return;
  try {
    const settings = await app.ensureSettings();
    wizard.enterWithSelection([id.value], settings.default_profile);
    ui.navigate("wizard", { step: 2, profile: wizard.profile });
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}

async function retryParse(): Promise<void> {
  if (retrying.value) return;
  try {
    await app.startScan();
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}
</script>

<template>
  <section class="view" id="view-detail" aria-label="会话详情" data-testid="view-detail">
    <TlEmpty
      v-if="!id"
      title="无法打开会话"
      :desc="error || '缺少会话 id'"
    >
      <TlButton variant="tint" size="sm" data-testid="detail-back" @click="backToList">返回会话列表</TlButton>
    </TlEmpty>

    <template v-else>
      <button class="back-link" type="button" data-testid="detail-back" @click="backToList">
        <TlIcon name="chev-l" />会话
      </button>

      <template v-if="loading && !dto">
        <div class="detail-head">
          <div style="flex: 1; min-width: 0">
            <TlSkeleton width="42%" height="26px" />
            <div class="sk-stack" style="margin-top: 12px">
              <TlSkeleton width="60%" height="13px" />
            </div>
          </div>
        </div>
        <div class="card pad">
          <div class="sk-stack">
            <TlSkeleton width="100%" height="76px" radius="14px" />
            <TlSkeleton width="100%" height="120px" radius="14px" />
            <TlSkeleton width="86%" height="64px" radius="14px" />
          </div>
        </div>
      </template>

      <TlEmpty
        v-else-if="error || !session"
        title="无法加载会话详情"
        :desc="error || '索引中找不到该会话'"
      >
        <TlButton variant="tint" size="sm" data-testid="detail-retry" @click="load">重试</TlButton>
        <TlButton variant="plain" size="sm" style="margin-left: 8px" @click="backToList">返回会话列表</TlButton>
      </TlEmpty>

      <template v-else>
        <div class="detail-head">
          <div style="min-width: 0">
            <h1 class="detail-title" :title="title" data-testid="detail-title">{{ title }}</h1>
            <div v-show="metaOpen" class="meta-line" data-testid="detail-meta">
              <span class="meta-item"><HarnessBadge :harness="session.harness" /></span>
              <template v-if="isParsed">
                <span v-if="run?.extensions?.client" class="meta-item">{{ run.extensions.client }}</span>
                <span class="meta-item"><TlIcon name="cpu" /><span>{{ run?.model || "—" }}</span></span>
                <span class="meta-item">
                  <TlIcon name="clock" /><span>{{ formatDateTime(run?.started_at ?? session.started_at) }}</span>
                </span>
                <span class="meta-item">{{ formatDuration(durationMs) }}</span>
                <span class="meta-item">{{ run ? run.steps.length : 0 }} 步</span>
                <span class="meta-item mono" :title="run?.cwd || undefined">{{ run?.cwd || "—" }}</span>
              </template>
              <template v-else>
                <span v-if="status === 'archived'" class="meta-item" data-testid="detail-status">
                  <StatusBadge status="archived" :error="errorReason" />
                </span>
                <span class="meta-item">
                  <TlIcon name="clock" /><span>{{ formatDateTime(session.started_at) }}</span>
                </span>
                <span class="meta-item mono" :title="sourceInfo?.source_path || session.source_path">
                  {{ sourceInfo?.source_dir || session.source_path }}
                </span>
              </template>
            </div>
          </div>
          <div class="detail-actions">
            <TlButton
              variant="plain"
              size="sm"
              icon="chev-d"
              data-testid="detail-meta-toggle"
              :aria-expanded="metaOpen"
              @click="metaOpen = !metaOpen"
            >
              {{ metaOpen ? "收起信息" : "展开信息" }}
            </TlButton>
            <TlButton variant="plain" icon="folder" data-testid="detail-open-source" @click="openSource">
              打开源目录
            </TlButton>
            <TlButton
              variant="primary"
              icon="export"
              data-testid="detail-export"
              :disabled="status === 'failed'"
              :title="status === 'failed' ? '解析失败，无法导出' : undefined"
              @click="exportThis"
            >
              {{ status === "archived" ? "导出此会话（归档）" : "导出此会话" }}
            </TlButton>
          </div>
        </div>

        <!-- 仅归档 -->
        <ArchivedPanel
          v-if="status === 'archived'"
          :reason="errorReason"
          :files="dto?.collected_files ?? []"
          :source-dir="sourceInfo?.source_dir ?? null"
          :open-dir="sourceOpenDir || sourceInfo?.source_dir || null"
        />

        <!-- 解析失败 -->
        <FailedPanel
          v-else-if="status === 'failed'"
          :session="session"
          :source-path="sourceInfo?.source_path ?? null"
          :open-dir="sourceOpenDir || null"
          :retrying="retrying"
          @retry="retryParse"
        />

        <!-- 解析成功 -->
        <template v-else-if="isParsed && run">
          <TlSegmented
            class="detail-tabs"
            :model-value="tab"
            :options="tabOptions"
            tabs
            aria-label="会话详情分区"
            test-id="detail-tabs"
            @update:model-value="setTab"
          />

          <div v-if="tab === 'p-timeline'" class="panel on" id="p-timeline" data-testid="panel-timeline">
            <div class="tl-wrap" :class="{ 'with-overview': overviewOpen }">
              <Timeline v-model:selected-turns="selectedTurns" :nodes="timelineNodes">
                <template #actions>
                  <TlButton size="sm" variant="tint" data-testid="trace-add-task" :disabled="!selectedTurns.length || linking" @click="openTaskPicker">
                    {{ selectedTurns.length ? '关联 ' + selectedTurns.length + ' 轮到任务' : '勾选轮次关联任务' }}
                  </TlButton>
                  <button
                    type="button"
                    class="trace-link"
                    data-testid="trace-overview"
                    :aria-expanded="overviewOpen"
                    @click="overviewOpen = !overviewOpen"
                  >
                    {{ overviewOpen ? "隐藏概览" : "显示概览" }}
                  </button>
                </template>
              </Timeline>
              <TlModal :open="taskDialog" title="将所选轮次关联到任务" @close="taskDialog = false">
                <p>第 {{ [...selectedTurns].sort((a, b) => a - b).join('、') }} 轮将作为本机来源。交付文件需另行选择。</p>
                <select v-model="targetId" class="input" data-testid="trace-task-target" aria-label="关联到" :disabled="linking">
                  <option value="">新建任务</option>
                  <option v-for="task in taskOptions" :key="task.task_id" :value="task.task_id">{{ taskLabel(task) }}</option>
                </select>
                <p v-if="linkError" role="alert" class="field-err">{{ linkError }}</p>
                <template #footer>
                  <TlButton @click="taskDialog = false">返回</TlButton>
                  <TlButton variant="tint" data-testid="trace-task-harbor" :disabled="linking" @click="linkTurns('harbor')">构造 Harbor 任务</TlButton>
                  <TlButton variant="primary" data-testid="trace-task-save" :disabled="linking" @click="linkTurns('work')">关联并打开任务</TlButton>
                </template>
              </TlModal>
              <Inspector v-if="overviewOpen" :run="run" :duration-ms="durationMs" :files="inspectorFiles" @go-files="goFiles" />
            </div>
          </div>

          <ToolsPanel v-else-if="tab === 'p-tools'" :steps="run.steps" />

          <FilesPanel v-else-if="tab === 'p-files'" :files="dto?.collected_files ?? []" />

          <template v-else-if="tab === 'p-git'">
            <GitPanel v-if="gitDto" :git="gitDto.git" :reason="gitDto.reason" />
            <TlSkeleton v-else width="100%" height="120px" radius="14px" />
          </template>

          <ReportPanel v-else :session-id="id" />
        </template>
      </template>
    </template>
  </section>
</template>
