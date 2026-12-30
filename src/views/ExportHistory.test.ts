import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import SettingsView from "./SettingsView.vue";
import DetailView from "./DetailView.vue";
import * as api from "../api";
import { __mock } from "../api/mock";
import type { HistoryEntry } from "../api/types";
import { useUiStore } from "../stores/ui";
import { delay, resetTestEnv, until } from "../test-helpers";
import { useToast } from "../components/ui/useToast";

const RICH = "dsh:ws-alpha/rag-rerank/session.jsonl";
const SECOND = "dsh:ws-alpha/prism-502/session.jsonl";
const THIRD = "wb:memory-channel/session.jsonl";

let wrapper: ReturnType<typeof mount> | null = null;
let pinia: ReturnType<typeof createPinia>;

beforeEach(() => {
  resetTestEnv("#view=settings");
  pinia = createPinia();
  setActivePinia(pinia);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
});

async function runExport(sessionIds: string[], profile: "annotation" | "internal" = "annotation") {
  const started = await api.startExport({ session_ids: sessionIds, profile, out_dir: null });
  let result = null as Awaited<ReturnType<typeof api.getExportResult>>;
  for (let i = 0; i < 200; i++) {
    result = await api.getExportResult(started.batch_id);
    if (result) break;
    await delay(40);
  }
  if (!result) throw new Error("导出结果未返回");
  return result;
}

async function mountSettings(): Promise<void> {
  try {
    window.history.replaceState(null, "", "#view=settings");
  } catch {
    window.location.hash = "#view=settings";
  }
  useUiStore(pinia).syncFromHash();
  wrapper = mount(SettingsView, { global: { plugins: [pinia] } });
  await flushPromises();
  await until(
    () =>
      wrapper!.find('[data-testid="history-row"]').exists() ||
      wrapper!.find('[data-testid="history-empty"]').exists() ||
      wrapper!.find('[data-testid="history-error"]').exists(),
    4000,
  );
  await flushPromises();
}

function seedEntry(i: number): HistoryEntry {
  const time = new Date(Date.UTC(2026, 11, 1, 10, 0, i)).toISOString();
  return {
    time,
    session_id: RICH,
    session_title: `种子会话 ${i}`,
    job_id: `job-seed-${i}`,
    job_dir: i === 24 ? "D:/out/job_s24" : null,
    profile: "annotation",
    status: "succeeded",
    ruleset_version: "1.3.0",
    lexicon_hash: "a".repeat(64),
    report: { rescan: { status: "PASS" } } as unknown as HistoryEntry["report"],
  };
}

describe("导出历史 · 空态与入口", () => {
  it("空 home：空态文案与「去导出向导」按钮，点击跳转向导", async () => {
    const ui = useUiStore(pinia);
    await mountSettings();
    const empty = wrapper!.get('[data-testid="history-empty"]');
    expect(empty.text()).toContain("还没有导出记录");
    expect(empty.text()).toContain("完成一次导出后会出现在这里");
    expect(wrapper!.find('[data-testid="history-clear"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="history-more"]').exists()).toBe(false);

    await wrapper!.get('[data-testid="history-go-export"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("wizard");
    expect(wrapper!.get('[data-testid="history-card"]').text()).toContain(
      "仅记录在本机 · 保留最近 100 条",
    );
  });
});

describe("导出历史 · 列表与跳转", () => {
  it("2 次成功 + 1 次失败：3 条按时间倒序，徽标/档位/目录名/标题正确，不泄露报告原文", async () => {
    const r1 = await runExport([RICH], "annotation");
    const r2 = await runExport([SECOND], "internal");
    __mock.setNextExportFail();
    const r3 = await runExport([THIRD], "annotation");
    const j1 = r1.jobs[0];
    const j2 = r2.jobs[0];
    const j3 = r3.jobs[0];
    expect(j1.status).toBe("succeeded");
    expect(j2.status).toBe("succeeded");
    expect(j3.status).toBe("failed");
    expect(j3.job_dir).toBeNull();

    const ui = useUiStore(pinia);
    await mountSettings();

    const rows = wrapper!.findAll('[data-testid="history-row"]');
    expect(rows).toHaveLength(3);
    // 时间倒序：失败（最后完成）→ 第二次成功 → 第一次成功
    expect(rows.map((r) => r.attributes("data-job-id"))).toEqual([j3.job_id, j2.job_id, j1.job_id]);
    expect(rows.map((r) => r.attributes("data-status"))).toEqual(["failed", "succeeded", "succeeded"]);

    // 结果徽标
    const statusTexts = rows.map((r) => r.get('[data-testid="history-status"]').text());
    expect(statusTexts).toEqual(["失败", "成功 PASS", "成功 PASS"]);
    expect(rows[0].get('[data-testid="history-status"]').classes()).toContain("b-red");
    expect(rows[1].get('[data-testid="history-status"]').classes()).toContain("b-green");

    // 会话标题与跳转按钮 title
    const titles = rows.map((r) => r.get('[data-testid="history-title"]').text());
    expect(titles).toEqual([j3.session_title, j2.session_title, j1.session_title]);
    expect(rows[2].get('[data-testid="history-title"]').attributes("title")).toBe(
      `查看会话：${j1.session_title}`,
    );

    // 档位徽标：失败行 annotation，第二次 internal
    const badges = rows.map((r) => r.find(".badge.b-blue, .badge.b-gray").text());
    expect(rows[0].text()).toContain("annotation");
    expect(rows[1].text()).toContain("internal");
    expect(badges.length).toBeGreaterThanOrEqual(3);

    // 产物目录名：成功为 job_xxx，失败为已清理
    const dirs = rows.map((r) => r.get('[data-testid="history-dir"]').text());
    expect(dirs).toEqual(["已清理", j2.job_name as string, j1.job_name as string]);

    // 失败行 error 可见；打开目录禁用并提示
    expect(rows[0].get(".hist-err").text()).toContain("整包复扫未通过");
    const failOpenDir = rows[0].get('[data-testid="history-open-dir"]');
    expect(failOpenDir.attributes("disabled")).toBeDefined();
    expect(failOpenDir.attributes("title")).toBe("目录已不存在");
    // 成功行打开目录可用且点击 Toast
    const okOpenDir = rows[2].get('[data-testid="history-open-dir"]');
    expect(okOpenDir.attributes("disabled")).toBeUndefined();
    expect(okOpenDir.attributes("title")).toBe("打开产物目录");
    await okOpenDir.trigger("click");
    await delay(60);
    await flushPromises();
    expect(useToast().state.message).toBe("已打开产物目录");

    // 历史列表不展示任何报告原文/摘要字段
    const cardHtml = wrapper!.get('[data-testid="history-card"]').html();
    for (const secret of ["excerpt", "total_hits", "long_base64", "[PHONE_1]", "redact_report", "rescan"]) {
      expect(cardHtml).not.toContain(secret);
    }

    // 查看报告 → 详情报告 Tab
    await rows[1].get('[data-testid="history-view-report"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("detail");
    expect(ui.route.id).toBe(SECOND);
    expect(ui.route.tab).toBe("p-report");

    // 会话标题 → 详情时间线 Tab
    await rows[2].get('[data-testid="history-title"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("detail");
    expect(ui.route.id).toBe(RICH);
    // p-timeline 为默认 Tab，不写入 hash
    expect(ui.route.tab).toBeUndefined();
    expect(window.location.hash).not.toContain("tab=");
  });

  it("删除 job 目录后该行打开目录禁用；查看报告仍显示历史摘要且 JSON 原件不可用", async () => {
    const result = await runExport([RICH]);
    const job = result.jobs[0];
    __mock.deleteJobDir(job.job_id);

    const ui = useUiStore(pinia);
    await mountSettings();
    const row = wrapper!.get('[data-testid="history-row"]');
    expect(row.attributes("data-job-id")).toBe(job.job_id);
    expect(row.get('[data-testid="history-dir"]').text()).toBe(job.job_name as string);
    const openDir = row.get('[data-testid="history-open-dir"]');
    expect(openDir.attributes("disabled")).toBeDefined();
    expect(openDir.attributes("title")).toBe("目录已不存在");

    // 查看报告 → 跳详情报告 Tab
    await row.get('[data-testid="history-view-report"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("detail");
    expect(ui.route.id).toBe(RICH);
    expect(ui.route.tab).toBe("p-report");

    // 详情报告 Tab 仍渲染历史摘要
    wrapper!.unmount();
    wrapper = mount(DetailView, { global: { plugins: [pinia] } });
    await flushPromises();
    await until(() => wrapper!.find('[data-testid="report-summary"]').exists(), 3000);
    await flushPromises();
    expect(wrapper!.get('[data-testid="report-title"]').text()).toBe("复扫通过 · PASS");
    const meta = wrapper!.get('[data-testid="report-history-meta"]');
    expect(meta.text()).toContain(job.job_name as string);
    expect(meta.text()).toContain("annotation");
    expect(wrapper!.get('[data-testid="panel-report"]').text()).not.toContain("13800138000");

    // JSON 原件读取失败 → Toast 并禁用按钮，摘要仍可见
    await wrapper!.get('[data-testid="report-json-btn"]').trigger("click");
    await delay(60);
    await flushPromises();
    expect(useToast().state.message).toContain("产物目录已不存在，仅显示历史摘要");
    const jsonBtn = wrapper!.get('[data-testid="report-json-btn"]');
    expect(jsonBtn.attributes("disabled")).toBeDefined();
    expect(wrapper!.find('[data-testid="report-json-modal"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="report-summary"]').exists()).toBe(true);
  });

  it("超过 20 条时首屏只展示 20 条，显示更多每次 +20", async () => {
    for (let i = 0; i < 25; i++) __mock.history.push(seedEntry(i));
    __mock.setJobDir("job-seed-24", "D:/out/job_s24");

    await mountSettings();
    let rows = wrapper!.findAll('[data-testid="history-row"]');
    expect(rows).toHaveLength(20);
    expect(rows[0].get('[data-testid="history-title"]').text()).toBe("种子会话 24");
    expect(rows[0].get('[data-testid="history-dir"]').text()).toBe("job_s24");
    expect(rows[0].get('[data-testid="history-open-dir"]').attributes("disabled")).toBeUndefined();
    expect(rows[19].get('[data-testid="history-title"]').text()).toBe("种子会话 5");
    expect(rows[19].get('[data-testid="history-dir"]').text()).toBe("已清理");

    const more = wrapper!.get('[data-testid="history-more"]');
    expect(more.text()).toBe("显示更多（剩余 5 条）");
    await more.trigger("click");
    await flushPromises();
    await until(() => wrapper!.findAll('[data-testid="history-row"]').length === 25, 3000);
    await flushPromises();

    rows = wrapper!.findAll('[data-testid="history-row"]');
    expect(rows).toHaveLength(25);
    expect(rows[24].get('[data-testid="history-title"]').text()).toBe("种子会话 0");
    expect(rows[24].get('[data-testid="history-status"]').text()).toBe("成功 PASS");
    expect(wrapper!.find('[data-testid="history-more"]').exists()).toBe(false);
  });

  it("清除历史记录：先确认弹窗，取消不改动，确认后清空并提示", async () => {
    __mock.history.push(seedEntry(1));
    __mock.history.push(seedEntry(2));
    __mock.setJobDir("job-seed-2", "D:/out/job_s2");

    await mountSettings();
    expect(wrapper!.findAll('[data-testid="history-row"]')).toHaveLength(2);

    await wrapper!.get('[data-testid="history-clear"]').trigger("click");
    await flushPromises();
    expect(wrapper!.get('[data-testid="history-clear-text"]').text()).toBe(
      "清除全部导出历史记录？不会删除已生成的产物目录。",
    );
    await wrapper!.get('[data-testid="history-clear-cancel"]').trigger("click");
    await delay(30);
    await flushPromises();
    expect(wrapper!.findAll('[data-testid="history-row"]')).toHaveLength(2);
    expect(__mock.history).toHaveLength(2);

    await wrapper!.get('[data-testid="history-clear"]').trigger("click");
    await flushPromises();
    await wrapper!.get('[data-testid="history-clear-confirm"]').trigger("click");
    await delay(80);
    await flushPromises();
    expect(useToast().state.message).toBe("已清除导出历史");
    expect(__mock.history).toHaveLength(0);
    expect(wrapper!.find('[data-testid="history-row"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="history-empty"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="history-clear"]').exists()).toBe(false);
  });
});
