<script setup lang="ts">
// 步骤 4：预检（将写入 / 预计产物 / 将跳过 / 风险提示 / 阻断错误）。
import { computed } from "vue";
import type { PreflightDto, Profile, WillSkipItem } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import TlBadge from "../ui/TlBadge.vue";
import TlButton from "../ui/TlButton.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import { approxSize, formatBytes } from "../../utils/format";

const props = withDefaults(
  defineProps<{
    dto: PreflightDto | null;
    loading: boolean;
    error: string | null;
    profile: Profile;
  }>(),
  {},
);
const emit = defineEmits<{ (e: "retry"): void; (e: "pick-dir"): void }>();

const jobTitle = computed(() => {
  const names = props.dto?.job_names ?? [];
  if (names.length === 0) return "job_<run_id>";
  if (names.length === 1) return names[0];
  return `${names[0]} 等 ${names.length} 个`;
});

const skipCountText = computed(() => {
  const n = props.dto?.will_skip.length ?? 0;
  return n > 0 ? `${n} 项` : "无跳过项";
});

function skipDotClass(kind: string): string {
  switch (kind) {
    case "oversize":
      return "o";
    case "secret_file":
    case "unreadable":
      return "r";
    default:
      return "g";
  }
}

function skipReasonLabel(kind: string): string {
  switch (kind) {
    case "binary":
      return "二进制";
    case "oversize":
      return "超出阈值";
    case "secret_file":
      return "密钥文件";
    case "missing":
      return "文件缺失";
    case "unreadable":
      return "不可读";
    case "unresolved":
      return "相对路径";
    default:
      return "";
  }
}

function skipTitle(item: WillSkipItem): string {
  return `${item.name} · ${skipReasonLabel(item.reason_kind) || item.reason_kind}`;
}
</script>

<template>
  <div class="wiz-panel on" data-testid="wiz-panel-preflight">
    <div class="wiz-h">导出前预检</div>
    <p class="wiz-d">确认将写入与将跳过的内容，再开始导出。</p>

    <div v-if="props.loading && !props.dto" class="pre-grid" data-testid="preflight-loading">
      <div class="pre-col">
        <div class="chk-box">
          <div class="sk-stack">
            <TlSkeleton width="42%" height="14px" />
            <TlSkeleton width="90%" height="12px" />
            <TlSkeleton width="80%" height="12px" />
            <TlSkeleton width="86%" height="12px" />
          </div>
        </div>
        <div class="card pad"><TlSkeleton width="100%" height="34px" radius="10px" /></div>
      </div>
      <div class="pre-col">
        <div class="chk-box">
          <div class="sk-stack">
            <TlSkeleton width="46%" height="14px" />
            <TlSkeleton width="88%" height="12px" />
            <TlSkeleton width="76%" height="12px" />
          </div>
        </div>
        <div class="chk-box"><TlSkeleton width="100%" height="42px" radius="10px" /></div>
      </div>
    </div>

    <div v-else-if="props.error && !props.dto" class="err-box" style="margin-top: 15px" data-testid="preflight-error">
      <TlIcon name="warn" />
      <div>
        <div>{{ props.error }}</div>
        <TlButton size="sm" variant="plain" style="margin-top: 8px" data-testid="preflight-retry" @click="emit('retry')">
          重试预检
        </TlButton>
      </div>
    </div>

    <template v-else-if="props.dto">
      <div class="pre-grid" data-testid="preflight-grid">
        <div class="pre-col">
          <div class="chk-box">
            <div class="chk-title">
              <TlIcon name="check" style="color: var(--green-ink)" />将写入
              <TlBadge tone="green">{{ props.dto.estimated_files }} 个文件 · {{ approxSize(props.dto.estimated_bytes) }}</TlBadge>
            </div>
            <div v-for="(item, i) in props.dto.will_write" :key="i" class="chk-item" data-testid="will-write-item">
              <i class="dotm"></i>
              <span class="nm" :title="item.detail || item.label">{{ item.label }}</span>
              <span class="val">{{ item.size_bytes != null ? formatBytes(item.size_bytes) : "" }}</span>
            </div>
          </div>

          <div class="card out-card" data-testid="preflight-out-card">
            <span class="appicon xs tone-blue"><TlIcon name="export" /></span>
            <div class="out-main">
              <div class="out-title" :title="jobTitle">预计产物 {{ jobTitle }}</div>
              <div class="out-sub" :title="props.dto.out_dir">
                输出到 {{ props.dto.out_dir }} · {{ approxSize(props.dto.estimated_bytes) }}
              </div>
            </div>
            <div class="out-actions">
              <TlBadge tone="blue">{{ props.profile }}</TlBadge>
              <TlButton size="sm" variant="plain" icon="folder" data-testid="wizard-pick-dir" @click="emit('pick-dir')">
                选择目录
              </TlButton>
            </div>
          </div>
        </div>

        <div class="pre-col">
          <div class="chk-box" data-testid="preflight-skip-box">
            <div class="chk-title">
              <TlIcon name="file" style="color: var(--ink-2)" />将跳过 / 仅哈希
              <TlBadge tone="gray">{{ skipCountText }}</TlBadge>
            </div>
            <div v-for="(item, i) in props.dto.will_skip" :key="i" class="chk-item" data-testid="will-skip-item">
              <i class="dotm" :class="skipDotClass(item.reason_kind)"></i>
              <span class="nm" :title="skipTitle(item)">{{ skipTitle(item) }}</span>
              <span class="val">{{ item.policy_label }}</span>
            </div>
            <div v-if="props.dto.will_skip.length === 0" class="chk-item">
              <i class="dotm g"></i><span class="nm">无跳过项</span>
            </div>
          </div>

          <div v-if="props.dto.risks.length > 0" class="chk-box risk" data-testid="preflight-risks">
            <div class="chk-title" style="color: var(--orange-ink)">
              <TlIcon name="warn" />风险提示
              <TlBadge tone="orange">{{ props.dto.risks.length }} 条</TlBadge>
            </div>
            <div
              v-for="(risk, i) in props.dto.risks"
              :key="i"
              class="chk-item wrap"
              style="color: var(--orange-ink); align-items: flex-start"
            >
              <i class="dotm o" style="margin-top: 6px"></i>
              <span class="nm">
                {{ risk.message }}<template v-if="risk.location">（{{ risk.location }}<template v-if="risk.length"> · {{ risk.length }} 字符</template>）</template>
              </span>
            </div>
          </div>
          <div v-else class="chk-box" data-testid="preflight-risks-empty">
            <div class="chk-item" style="padding-top: 0">
              <i class="dotm g"></i><span class="nm">未发现需复核项</span>
            </div>
          </div>

          <div class="wiz-note" style="margin-top: 0">
            <TlIcon name="shield" />
            <span>开始导出后会在末尾对整包复扫；若复扫 <b>FAIL</b>，导出判定失败并自动清理残缺产物。</span>
          </div>
        </div>
      </div>

      <div v-if="props.dto.notices.length > 0" class="callout info static" style="margin-top: 12px" data-testid="preflight-notices">
        <TlIcon name="doc" />
        <div>
          <div v-for="(n, i) in props.dto.notices" :key="i">{{ n }}</div>
        </div>
      </div>

      <div v-if="props.dto.blocking_errors.length > 0" class="err-box" style="margin-top: 12px" role="alert" data-testid="preflight-blocking">
        <TlIcon name="warn" />
        <div>
          <b>预检未通过，无法开始导出：</b>
          <ul>
            <li v-for="(e, i) in props.dto.blocking_errors" :key="i">{{ e }}</li>
          </ul>
        </div>
      </div>
    </template>
  </div>
</template>
