<script setup lang="ts">
// 文件 Tab：rel_path / 角色 / 大小 / SHA-256 短值 / 缺失与不可读状态 / 打开位置。
import type { CollectedFile } from "../../api/types";
import * as api from "../../api";
import { toApiError } from "../../api/types";
import TlEmpty from "../ui/TlEmpty.vue";
import TlBadge from "../ui/TlBadge.vue";
import { useToast } from "../ui/useToast";
import { dirOf, formatBytes, roleLabel, roleTone, shortSha, truncateMiddle } from "../../utils/format";

const props = defineProps<{ files: CollectedFile[] }>();
const toast = useToast();

function displayPath(file: CollectedFile): string {
  return file.rel_path || file.path;
}

function titlePath(file: CollectedFile): string {
  return file.rel_path ? `${file.rel_path} · ${file.path}` : file.path;
}

async function reveal(file: CollectedFile): Promise<void> {
  try {
    await api.openLocalPath(file.path);
    toast.show("已打开文件位置");
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}
</script>

<template>
  <div class="panel on" id="p-files" data-testid="panel-files">
    <div v-if="props.files.length === 0" class="panel-card">
      <TlEmpty title="本会话未关联文件" desc="本会话的步骤中没有可采集的文件路径。" />
    </div>
    <div v-else class="panel-card">
      <div class="ph pg4">
        <span>文件</span><span>角色</span><span>大小</span><span>SHA-256</span><span>操作</span>
      </div>
      <div v-for="file in props.files" :key="file.path" class="prow pg4" data-testid="file-row">
        <div class="cell">
          <div class="fname" :title="titlePath(file)">{{ truncateMiddle(displayPath(file), 64) }}</div>
          <div class="sub" :title="file.path">{{ dirOf(file.path) || "—" }}</div>
        </div>
        <span><TlBadge :tone="roleTone(file.role)">{{ roleLabel(file.role) }}</TlBadge></span>
        <span class="dim">{{ file.size != null ? formatBytes(file.size) : "—" }}</span>
        <span class="dim mono" :title="file.sha256 || '无哈希'">{{ shortSha(file.sha256) }}</span>
        <span class="ops">
          <template v-if="file.read_error">
            <TlBadge tone="red" :title="file.read_error">不可读</TlBadge>
          </template>
          <template v-else-if="!file.exists">
            <TlBadge tone="orange" title="文件不存在，导出时跳过">文件已缺失</TlBadge>
          </template>
          <button
            v-else
            type="button"
            class="chip-btn"
            data-testid="file-reveal"
            @click="reveal(file)"
          >
            打开位置
          </button>
        </span>
      </div>
    </div>
  </div>
</template>
