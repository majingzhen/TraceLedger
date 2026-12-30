<script setup lang="ts">
// 归档态：降级原因 + 说明条 + 归档文件清单（相对路径/大小/SHA-256 短值/状态）+ 打开归档目录；不伪造时间线。
import { computed } from "vue";
import type { CollectedFile } from "../../api/types";
import * as api from "../../api";
import { toApiError } from "../../api/types";
import TlButton from "../ui/TlButton.vue";
import TlEmpty from "../ui/TlEmpty.vue";
import TlBadge from "../ui/TlBadge.vue";
import { useToast } from "../ui/useToast";
import { formatBytes, shortSha, truncateMiddle } from "../../utils/format";

const props = defineProps<{
  reason?: string | null;
  files: CollectedFile[];
  sourceDir?: string | null;
  openDir?: string | null;
}>();
const toast = useToast();

const reasonText = computed(() => {
  const r = props.reason?.trim();
  return r ? r : "原始归档，未识别到结构化步骤";
});

async function openArchiveDir(): Promise<void> {
  const target = props.openDir || props.sourceDir || "";
  if (!target) {
    toast.show("未找到归档目录", "warn");
    return;
  }
  try {
    await api.openLocalPath(target);
    toast.show("已打开归档目录");
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}

function nameOf(file: CollectedFile): string {
  return file.rel_path || file.path;
}

function isUnreadable(file: CollectedFile): boolean {
  return file.exists && (!file.sha256 || !!file.read_error);
}

function stateLabel(file: CollectedFile): string {
  if (!file.exists) return "缺失";
  if (isUnreadable(file)) return "不可读";
  return "存在";
}

function stateTone(file: CollectedFile): "green" | "orange" {
  return file.exists && !isUnreadable(file) ? "green" : "orange";
}
</script>

<template>
  <div class="panel on" data-testid="panel-archived">
    <div class="callout static" style="margin-bottom: 10px">
      <span>
        <b>仅归档会话</b>：{{ reasonText }}。该类会话不包含结构化时间线。
      </span>
    </div>
    <div class="archived-note" data-testid="archived-note" style="margin-bottom: 12px">
      该会话无法结构化解析，仅保留归档文件；导出时将按文件级脱敏处理
    </div>

    <div class="panel-card">
      <div class="ph pg-arch">
        <span>相对路径</span><span>大小</span><span>SHA-256</span><span>状态</span>
      </div>
      <template v-if="props.files.length > 0">
        <div v-for="file in props.files" :key="file.path" class="prow pg-arch" data-testid="archived-file-row">
          <div class="cell">
            <div class="fname" :title="file.path">{{ truncateMiddle(nameOf(file), 64) }}</div>
          </div>
          <span class="dim">{{ file.size != null ? formatBytes(file.size) : "—" }}</span>
          <span class="dim mono" :title="file.sha256 || file.read_error || '无哈希'">
            {{ file.sha256 ? shortSha(file.sha256) : "—" }}
          </span>
          <div class="cell">
            <TlBadge :tone="stateTone(file)" :title="file.read_error || undefined">
              {{ stateLabel(file) }}
            </TlBadge>
            <div v-if="isUnreadable(file) && file.read_error" class="sub" :title="file.read_error">
              {{ truncateMiddle(file.read_error, 24) }}
            </div>
          </div>
        </div>
      </template>
      <TlEmpty v-else title="未发现可归档文件" desc="源目录下没有可纳入归档包的文件。" />
    </div>

    <div class="wiz-btns">
      <TlButton variant="plain" icon="folder" data-testid="archived-open-dir" @click="openArchiveDir">
        打开归档目录
      </TlButton>
    </div>
  </div>
</template>
