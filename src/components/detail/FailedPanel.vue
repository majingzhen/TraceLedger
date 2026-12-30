<script setup lang="ts">
// 解析失败态：红色说明 + 错误原因 + 源路径（可复制）+ 打开源目录 + 重试解析；不显示 Tabs。
import { ref } from "vue";
import type { SessionEntry } from "../../api/types";
import * as api from "../../api";
import { toApiError } from "../../api/types";
import TlButton from "../ui/TlButton.vue";
import TlIcon from "../ui/TlIcon.vue";
import { useToast } from "../ui/useToast";
import { copyText } from "../../utils/format";

const props = defineProps<{
  session: SessionEntry;
  sourcePath?: string | null;
  openDir?: string | null;
  retrying?: boolean;
}>();
const emit = defineEmits<{ (e: "retry"): void }>();
const toast = useToast();
const copied = ref(false);

function copyPath(): void {
  const p = props.sourcePath || props.session.source_path;
  copyText(p);
  copied.value = true;
  toast.show("已复制源路径");
  setTimeout(() => {
    copied.value = false;
  }, 1200);
}

async function openDir(): Promise<void> {
  const target = props.openDir || props.sourcePath || props.session.source_path;
  try {
    await api.openLocalPath(target);
    toast.show("已打开源目录");
  } catch (err) {
    toast.show(toApiError(err).message, "warn");
  }
}
</script>

<template>
  <div class="panel on" data-testid="panel-failed">
    <div class="err-box" role="alert" style="margin-bottom: 12px">
      <TlIcon name="warn" />
      <div>
        <b>解析失败</b>：该会话的源文件无法完成结构化解析，因此不展示时间线、工具统计与文件清单。
      </div>
    </div>

    <div class="card pad">
      <div class="sec-title" style="margin-bottom: 8px">错误原因</div>
      <p class="plain" data-testid="failed-error">{{ props.session.error || "未知解析错误" }}</p>

      <div class="sec-title" style="margin: 16px 0 8px">源路径</div>
      <div class="path-copy">
        <code data-testid="failed-source-path">{{ props.sourcePath || props.session.source_path }}</code>
        <button type="button" class="copy-btn" title="复制路径" aria-label="复制路径" @click="copyPath">
          <TlIcon name="copy" />
        </button>
      </div>

      <div class="wiz-btns">
        <TlButton variant="plain" icon="folder" data-testid="failed-open-dir" @click="openDir">打开源目录</TlButton>
        <TlButton
          variant="tint"
          icon="refresh"
          data-testid="failed-retry"
          :disabled="retrying"
          @click="emit('retry')"
        >
          {{ retrying ? "正在重试…" : "重试解析" }}
        </TlButton>
      </div>
    </div>
  </div>
</template>
