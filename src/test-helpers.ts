// 测试辅助：等待条件成立与重置 mock / 本地状态。
import { __mock } from "./api/mock";
import { resetToastForTest } from "./components/ui/useToast";

export async function until(predicate: () => boolean, timeout = 5000): Promise<void> {
  const start = Date.now();
  while (!predicate()) {
    if (Date.now() - start > timeout) throw new Error("until: 等待条件超时");
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

export async function delay(ms: number): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, ms));
}

export function resetTestEnv(hash = "#view=home"): void {
  __mock.reset();
  resetToastForTest();
  try {
    localStorage.clear();
  } catch {
    // 忽略
  }
  try {
    window.history.replaceState(null, "", hash);
  } catch {
    window.location.hash = hash;
  }
}
