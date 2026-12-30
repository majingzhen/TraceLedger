import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import * as api from "../api";
import { __mock } from "../api/mock";
import DetailView from "./DetailView.vue";
import { useUiStore } from "../stores/ui";
import { delay, until } from "../test-helpers";
import { useToast } from "../components/ui/useToast";

const RICH = "dsh:ws-alpha/rag-rerank/session.jsonl";
const SECOND = "dsh:ws-alpha/prism-502/session.jsonl";

let wrapper: ReturnType<typeof mount> | null = null;
let pinia: ReturnType<typeof createPinia>;

beforeEach(() => {
  pinia = createPinia();
  setActivePinia(pinia);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
});

async function runExport(sessionId: string) {
  const started = await api.startExport({ session_ids: [sessionId], profile: "annotation", out_dir: null });
  let result = null as Awaited<ReturnType<typeof api.getExportResult>>;
  for (let i = 0; i < 100; i++) {
    result = await api.getExportResult(started.batch_id);
    if (result) break;
    await delay(50);
  }
  if (!result) throw new Error("导出结果未返回");
  return result;
}

async function openReportTab(id: string): Promise<void> {
  // 注意：不能调用 __mock.reset()，否则清空刚导出的历史记录
  try {
    window.history.replaceState(null, "", `#view=detail&id=${encodeURIComponent(id)}&tab=p-report`);
  } catch {
    window.location.hash = `#view=detail&id=${encodeURIComponent(id)}&tab=p-report`;
  }
  const ui = useUiStore(pinia);
  ui.syncFromHash();
  wrapper = mount(DetailView, { global: { plugins: [pinia] } });
  await flushPromises();
  await delay(80);
  await flushPromises();
}

describe("详情报告 Tab 与 ReportSummary", () => {
  it("导出后显示 PASS 环、六类命中卡、启发项；JSON 弹窗为合法 JSON 且可 Esc 关闭", async () => {
    const result = await runExport(RICH);
    const job = result.jobs[0];
    expect(job.status).toBe("succeeded");

    await openReportTab(RICH);
    await until(() => wrapper!.find('[data-testid="report-summary"]').exists(), 3000);
    await flushPromises();
    expect(wrapper!.get('[data-testid="report-title"]').text()).toBe("复扫通过 · PASS");
    expect(wrapper!.find(".pass-ring").classes()).not.toContain("fail");

    const cards = wrapper!.findAll('[data-testid="report-hit-card"]');
    expect(cards).toHaveLength(6);
    const labels = cards.map((c) => c.get(".lab").text());
    expect(labels).toEqual(["PII", "凭证 Credential", "路径身份", "网络 Network", "业务敏感词", "自定义 Custom"]);
    const pii = cards[0];
    expect(pii.get(".num").text()).toContain("12");
    expect(pii.get(".ex").text()).toContain("[PHONE_1]");
    expect(pii.get(".ex").text()).toContain("[EMAIL_2]");
    expect(cards[5].get(".ex").text()).toBe("无命中");

    const heur = wrapper!.get('[data-testid="report-heuristics"]');
    expect(heur.text()).toContain("启发项 1 条");
    expect(heur.text()).toContain("检测到 1 处超长 base64 片段");
    expect(heur.text()).toContain("steps[10].result");

    const meta = wrapper!.get('[data-testid="report-history-meta"]');
    expect(meta.text()).toContain(job.job_name ?? "");
    expect(meta.text()).toContain("annotation");

    // 点击查看 JSON 原件
    await wrapper!.get('[data-testid="report-json-btn"]').trigger("click");
    await delay(40);
    await flushPromises();
    expect(wrapper!.find('[data-testid="report-json-modal"]').exists()).toBe(true);
    const text = wrapper!.get('[data-testid="report-json-text"]').text();
    const parsed = JSON.parse(text);
    expect(parsed.rescan.status).toBe("PASS");
    expect(parsed.summary.total_hits).toBe(30);

    // Esc 关闭
    await wrapper!.get('[role="dialog"]').trigger("keydown", { key: "Escape" });
    await flushPromises();
    expect(wrapper!.find('[data-testid="report-json-modal"]').exists()).toBe(false);
  });

  it("删除产物目录后点击查看 JSON 提示 Toast 且按钮禁用", async () => {
    const result = await runExport(RICH);
    const job = result.jobs[0];
    __mock.deleteJobDir(job.job_id);

    await openReportTab(RICH);
    await until(() => wrapper!.find('[data-testid="report-json-btn"]').exists(), 3000);
    const btn = wrapper!.get('[data-testid="report-json-btn"]');
    expect(btn.attributes("disabled")).toBeUndefined();
    await btn.trigger("click");
    await delay(40);
    await flushPromises();
    expect(useToast().state.message).toContain("产物目录已不存在，仅显示历史摘要");
    const btn2 = wrapper!.get('[data-testid="report-json-btn"]');
    expect(btn2.attributes("disabled")).toBeDefined();
    expect(btn2.attributes("title")).toBe("产物目录已不存在，仅显示历史摘要");
    expect(wrapper!.find('[data-testid="report-json-modal"]').exists()).toBe(false);
  });

  it("无启发项的会话显示「未发现需复核项」；报告文本不含任何原始敏感串", async () => {
    await runExport(SECOND);
    await openReportTab(SECOND);
    await until(() => wrapper!.find('[data-testid="report-summary"]').exists(), 3000);
    await flushPromises();
    expect(wrapper!.find('[data-testid="report-heuristics-empty"]').text()).toContain("未发现需复核项");
    const text = wrapper!.get('[data-testid="panel-report"]').text();
    expect(text).not.toContain("13800138000");
    expect(text).not.toContain("@example.com");
    expect(text).not.toContain("/Users/alex");
  });
});
