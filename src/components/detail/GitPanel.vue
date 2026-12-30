<script setup lang="ts">
// Git Tab：commits 倒序卡片 + 按文件着色 diff（文本节点渲染，防 XSS）；无 Git 时为中性卡 + 原因 + 如何关联。
import { computed } from "vue";
import type { GitCommit, GitInfo } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import { formatDateTime } from "../../utils/format";
import { parseUnifiedDiff } from "../../utils/diff";

const props = defineProps<{ git?: GitInfo | null; reason?: string | null }>();

/** 单文件最多渲染的行数，超出在底部提示 */
const MAX_RENDER_LINES = 2000;

const REASON_TEXT: Record<string, string> = {
  not_a_git_repo: "会话工作目录不在 Git 仓库内",
  no_commits_matched: "会话时间窗内没有涉及关联文件的提交",
  missing_time_window: "会话缺少起止时间，无法匹配提交",
  missing_cwd: "会话缺少工作目录，无法定位 Git 仓库",
  git_unavailable: "未检测到 Git 命令，无法完成提交对齐",
  git_timeout: "Git 命令超时，未能完成提交对齐",
  git_failed: "Git 命令执行失败，未能完成提交对齐",
};

const reasonText = computed(() => {
  const code = props.reason ?? "";
  return REASON_TEXT[code] ?? "未找到与本会话关联的 Git 提交";
});

const commits = computed<GitCommit[]>(() => {
  const list = props.git?.commits ?? [];
  return list
    .map((commit, index) => ({ commit, index }))
    .sort((a, b) => {
      const ta = a.commit.time ? Date.parse(a.commit.time) : Number.NaN;
      const tb = b.commit.time ? Date.parse(b.commit.time) : Number.NaN;
      const ha = Number.isNaN(ta);
      const hb = Number.isNaN(tb);
      if (ha && hb) return a.index - b.index;
      if (ha) return 1;
      if (hb) return -1;
      if (tb !== ta) return tb - ta;
      return a.index - b.index;
    })
    .map((item) => item.commit);
});

function commitShort(commit: GitCommit): string {
  return commit.short_sha || commit.sha.slice(0, 7);
}

const diffCards = computed(() => {
  const refs = props.git?.diff_refs ?? [];
  return refs.map((ref, index) => {
    const all = parseUnifiedDiff(ref.patch);
    return {
      key: `${index}:${ref.path}`,
      ref,
      shown: all.slice(0, MAX_RENDER_LINES),
      total: all.length,
      truncated: all.length > MAX_RENDER_LINES,
    };
  });
});
</script>

<template>
  <div class="panel on git-panel" id="p-git" data-testid="panel-git">
    <div v-if="!props.git" class="panel-card git-empty" data-testid="git-empty">
      <div class="git-empty-ic"><TlIcon name="git" /></div>
      <div class="git-empty-title">未关联 Git</div>
      <div class="git-empty-desc" data-testid="git-empty-reason">{{ reasonText }}</div>
      <div class="git-howto" data-testid="git-howto">
        <TlIcon name="warn" />
        <div>
          <strong>如何关联</strong>
          <span>会话 cwd 需位于 git 工作区，且在会话起止时间 ± 设置窗口内有改动关联文件的提交。</span>
        </div>
      </div>
    </div>

    <template v-else>
      <div class="commit-list" data-testid="git-commits">
        <div v-for="commit in commits" :key="commit.sha" class="card commit" data-testid="git-commit">
          <span class="hash" data-testid="commit-short" :title="commit.sha">{{ commitShort(commit) }}</span>
          <span class="msg">{{ commit.message }}</span>
          <span class="who">{{ formatDateTime(commit.time) }}</span>
        </div>
      </div>

      <div v-if="diffCards.length === 0" class="panel-card git-no-diff" data-testid="git-no-diff">
        该提交未产生文本差异
      </div>

      <template v-else>
        <div v-for="card in diffCards" :key="card.key" class="diff-card" data-testid="diff-card">
          <div class="diff-head">
            <TlIcon name="file" class="diff-ic" />
            <span class="fname" :title="card.ref.path">{{ card.ref.path }}</span>
            <span class="diff-stat">
              <span class="add">+{{ card.ref.additions }}</span>
              <span class="del">−{{ card.ref.deletions }}</span>
            </span>
          </div>
          <div class="diff" role="region" :aria-label="`${card.ref.path} 差异`" tabindex="0">
            <div
              v-for="(line, index) in card.shown"
              :key="index"
              class="dl"
              :class="line.kind"
              data-testid="diff-row"
              :data-kind="line.kind"
            >
              <template v-if="line.kind === 'hunk'">
                <span class="ln">…</span><span class="ln"></span><span class="sg"></span><span class="tx">{{ line.text }}</span>
              </template>
              <template v-else-if="line.kind === 'add'">
                <span class="ln"></span><span class="ln">{{ line.newNo }}</span><span class="sg">+</span><span class="tx">{{ line.text }}</span>
              </template>
              <template v-else-if="line.kind === 'del'">
                <span class="ln">{{ line.oldNo }}</span><span class="ln"></span><span class="sg">−</span><span class="tx">{{ line.text }}</span>
              </template>
              <template v-else-if="line.kind === 'ctx'">
                <span class="ln">{{ line.oldNo }}</span><span class="ln">{{ line.newNo }}</span><span class="sg"> </span><span class="tx">{{ line.text }}</span>
              </template>
              <template v-else>
                <span class="ln"></span><span class="ln"></span><span class="sg"></span><span class="tx">{{ line.text }}</span>
              </template>
            </div>
          </div>
          <div v-if="card.truncated" class="diff-foot" data-testid="diff-truncated">
            仅显示前 {{ MAX_RENDER_LINES }} 行 · 共 {{ card.total }} 行
          </div>
        </div>
      </template>
    </template>
  </div>
</template>
